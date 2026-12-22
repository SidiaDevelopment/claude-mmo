struct Globals {
    view_projection: mat4x4<f32>,
    light_view_projection: mat4x4<f32>,
    // Direction the light travels in, normalised.
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    // Ambient light from above and from below.
    sky_light: vec4<f32>,
    ground_light: vec4<f32>,
    sky_color: vec4<f32>,
    fog_color: vec4<f32>,
    camera_position: vec4<f32>,
    // From the camera to the middle of the view at a distance of 1, and from
    // there to its right and upper edge.
    view_forward: vec4<f32>,
    view_right: vec4<f32>,
    view_up: vec4<f32>,
    // Start in metres, 1 / (end - start), 1 if there is any.
    fog: vec4<f32>,
    // Exposure, 1 if there is tone mapping, 1 if there is ambient occlusion.
    tone: vec4<f32>,
    // 1 if there is baked light, 1 if there is a light map as well, strength of
    // the ambient occlusion where it is used.
    baked: vec4<f32>,
    // 1 if materials have detail, 1 if ground is displaced.
    detail: vec4<f32>,
    // Texel size in metres, texels per side, 1 / depth range, 1 if enabled.
    shadow: vec4<f32>,
}

// Each has a number for the first texture and the two layers.
struct GroundSettings {
    // Scale and relief of the first layer and of the second one.
    layers: vec4<f32>,
    // Height from black to white in metres; 1 if there is any detail.
    metres: vec4<f32>,
    // The height that stays where the mesh is.
    level: vec4<f32>,
    // The smaller version of the detail that a vertex reads.
    mip: vec4<f32>,
    // Distance at which the displacement begins to fade, 1 / (end - start).
    fade: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
// Joint matrices of all animated instances.
@group(0) @binding(1) var<storage, read> palette: array<mat4x4<f32>>;
@group(1) @binding(0) var base_color: texture_2d<f32>;
@group(1) @binding(1) var base_color_sampler: sampler;
// Only for materials with detail: direction to the right and up, roughness, and
// how metallic it is, or for ground its height. See `detail.rs`.
@group(1) @binding(2) var detail_map: texture_2d<f32>;
// Only for ground.
@group(1) @binding(3) var layer_1: texture_2d<f32>;
@group(1) @binding(4) var layer_2: texture_2d<f32>;
@group(1) @binding(5) var layer_1_detail: texture_2d<f32>;
@group(1) @binding(6) var layer_2_detail: texture_2d<f32>;
@group(1) @binding(7) var<uniform> ground: GroundSettings;
@group(2) @binding(0) var shadow_map: texture_depth_2d;
@group(2) @binding(1) var shadow_sampler: sampler_comparison;
// How much ambient light arrives at each pixel.
@group(2) @binding(2) var occlusion: texture_2d<f32>;
@group(2) @binding(3) var lightmap: texture_2d<f32>;
@group(2) @binding(4) var lightmap_sampler: sampler;

// Values of `Instance::light_kind`.
const LIT_BY_LIGHTMAP: u32 = 1u;
const LIT_BY_CUBE: u32 = 2u;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) glow: f32,
    @location(12) uv: vec2<f32>,
    @location(13) lightmap_uv: vec2<f32>,
    @location(15) tangent: vec4<f32>,
}

struct InstanceInput {
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
    @location(8) tint: vec4<f32>,
    // First joint, kind of ambient light, last two colours of the ambient cube.
    @location(9) numbers: vec4<u32>,
    // The other colours of the cube, or offset and scale in the light map.
    @location(14) light: vec4<u32>,
}

struct SkinInput {
    @location(10) joints: vec4<u32>,
    @location(11) weights: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) glow: f32,
    @location(4) uv: vec2<f32>,
    // Taken inside of the triangle even where only the pixel's edge touches
    // it: outside is the light of something else.
    @location(5) @interpolate(perspective, centroid) lightmap_uv: vec2<f32>,
    // From the ambient cube.
    @location(6) ambient: vec3<f32>,
    @location(7) @interpolate(flat) light_kind: u32,
    @location(8) layers: vec2<f32>,
    @location(9) tangent: vec4<f32>,
    // The ambient cube itself, for normal maps.
    @location(10) @interpolate(flat) cube_xy: vec4<u32>,
    @location(11) @interpolate(flat) cube_z: vec2<u32>,
}

struct ShadowOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
}

fn model_matrix(instance: InstanceInput) -> mat4x4<f32> {
    return mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
}

fn skin_matrix(skin: SkinInput, first_joint: u32) -> mat4x4<f32> {
    return palette[first_joint + skin.joints.x] * skin.weights.x
        + palette[first_joint + skin.joints.y] * skin.weights.y
        + palette[first_joint + skin.joints.z] * skin.weights.z
        + palette[first_joint + skin.joints.w] * skin.weights.w;
}

// Three numbers with 9 bits each and a common exponent, like `Rgb9e5Ufloat`.
fn unpack_color(packed: u32) -> vec3<f32> {
    let digits = vec3<u32>(packed, packed >> 9u, packed >> 18u) & vec3<u32>(511u);
    return vec3<f32>(digits) * exp2(f32(packed >> 27u) - 24.0);
}

// What a surface receives from an ambient cube.
fn cube_light(xy: vec4<u32>, z: vec2<u32>, normal: vec3<f32>) -> vec3<f32> {
    let facing_x = select(xy.x, xy.y, normal.x < 0.0);
    let facing_y = select(xy.z, xy.w, normal.y < 0.0);
    let facing_z = select(z.x, z.y, normal.z < 0.0);
    let part = normal * normal;
    return unpack_color(facing_x) * part.x
        + unpack_color(facing_y) * part.y
        + unpack_color(facing_z) * part.z;
}

fn shade_vertex(vertex: VertexInput, instance: InstanceInput, model: mat4x4<f32>) -> VertexOutput {
    let world = model * vec4<f32>(vertex.position, 1.0);
    // Inverse transpose of the upper 3x3 part times its determinant; keeps
    // normals perpendicular under uneven scaling.
    let normals = mat3x3<f32>(
        cross(model[1].xyz, model[2].xyz),
        cross(model[2].xyz, model[0].xyz),
        cross(model[0].xyz, model[1].xyz),
    );
    var out: VertexOutput;
    out.clip_position = globals.view_projection * world;
    out.world = world.xyz;
    out.normal = normalize(normals * vertex.normal);
    out.color = vertex.color.rgb * instance.tint.rgb;
    out.glow = vertex.glow;
    out.uv = vertex.uv;
    out.light_kind = instance.numbers.y;
    if out.light_kind == LIT_BY_LIGHTMAP {
        let place = bitcast<vec4<f32>>(instance.light);
        out.lightmap_uv = place.xy + vertex.lightmap_uv * place.zw;
    }
    if out.light_kind == LIT_BY_CUBE {
        out.cube_xy = instance.light;
        out.cube_z = instance.numbers.zw;
        out.ambient = cube_light(out.cube_xy, out.cube_z, out.normal);
    }
    // Mirroring the model must not mirror what is up in the texture.
    let mirrored = sign(dot(normals[0], model[0].xyz));
    let along = model * vec4<f32>(vertex.tangent.xyz, 0.0);
    out.tangent = vec4<f32>(
        along.xyz / max(length(along.xyz), 1e-6),
        vertex.tangent.w * mirrored,
    );
    return out;
}

@vertex
fn vs_fixed(vertex: VertexInput, instance: InstanceInput) -> VertexOutput {
    return shade_vertex(vertex, instance, model_matrix(instance));
}

@vertex
fn vs_layered(
    vertex: VertexInput,
    instance: InstanceInput,
    @location(10) layers: vec2<f32>,
) -> VertexOutput {
    var out = shade_vertex(vertex, instance, model_matrix(instance));
    out.layers = layers;
    return out;
}

// How far the ground at a vertex is from the mesh, in metres. Every pass has to
// get the same, or shadows would not fit.
fn displacement(uv: vec2<f32>, layers: vec2<f32>, world: vec3<f32>) -> f32 {
    let distance = distance(world, globals.camera_position.xyz);
    let amount = globals.detail.y
        * (1.0 - smoothstep(0.0, 1.0, (distance - ground.fade.x) * ground.fade.y));
    if amount <= 0.0 {
        return 0.0;
    }
    let at_1 = uv * ground.layers.x;
    let at_2 = uv * ground.layers.z;
    let height = vec3<f32>(
        textureSampleLevel(detail_map, base_color_sampler, uv, ground.mip.x).a,
        textureSampleLevel(layer_1_detail, base_color_sampler, at_1, ground.mip.y).a,
        textureSampleLevel(layer_2_detail, base_color_sampler, at_2, ground.mip.z).a,
    );
    let moved = (height - ground.level.xyz) * ground.metres.xyz;
    let first = mix(moved.x, moved.y, height_share(height.y, layers.x, ground.layers.y));
    let second = mix(first, moved.z, height_share(height.z, layers.y, ground.layers.w));
    return second * amount;
}

@vertex
fn vs_displaced(
    vertex: VertexInput,
    instance: InstanceInput,
    @location(10) layers: vec2<f32>,
) -> VertexOutput {
    var out = shade_vertex(vertex, instance, model_matrix(instance));
    out.layers = layers;
    out.world += out.normal * displacement(vertex.uv, layers, out.world);
    out.clip_position = globals.view_projection * vec4<f32>(out.world, 1.0);
    return out;
}

// For the passes that only want the shape.
fn displaced_world(vertex: VertexInput, instance: InstanceInput, layers: vec2<f32>) -> vec4<f32> {
    let full = shade_vertex(vertex, instance, model_matrix(instance));
    let moved = full.normal * displacement(vertex.uv, layers, full.world);
    return vec4<f32>(full.world + moved, 1.0);
}

@vertex
fn vs_displaced_shadow(
    vertex: VertexInput,
    instance: InstanceInput,
    @location(10) layers: vec2<f32>,
) -> ShadowOutput {
    let world = displaced_world(vertex, instance, layers);
    return ShadowOutput(globals.light_view_projection * world, vertex.uv);
}

@vertex
fn vs_displaced_depth(
    vertex: VertexInput,
    instance: InstanceInput,
    @location(10) layers: vec2<f32>,
) -> ShadowOutput {
    let world = displaced_world(vertex, instance, layers);
    return ShadowOutput(globals.view_projection * world, vertex.uv);
}

@vertex
fn vs_skinned(vertex: VertexInput, instance: InstanceInput, skin: SkinInput) -> VertexOutput {
    let model = model_matrix(instance) * skin_matrix(skin, instance.numbers.x);
    return shade_vertex(vertex, instance, model);
}

@vertex
fn vs_fixed_shadow(vertex: VertexInput, instance: InstanceInput) -> ShadowOutput {
    let world = model_matrix(instance) * vec4<f32>(vertex.position, 1.0);
    return ShadowOutput(globals.light_view_projection * world, vertex.uv);
}

@vertex
fn vs_skinned_shadow(
    vertex: VertexInput,
    instance: InstanceInput,
    skin: SkinInput,
) -> ShadowOutput {
    let model = model_matrix(instance) * skin_matrix(skin, instance.numbers.x);
    let world = model * vec4<f32>(vertex.position, 1.0);
    return ShadowOutput(globals.light_view_projection * world, vertex.uv);
}

@vertex
fn vs_fixed_depth(vertex: VertexInput, instance: InstanceInput) -> ShadowOutput {
    let world = model_matrix(instance) * vec4<f32>(vertex.position, 1.0);
    return ShadowOutput(globals.view_projection * world, vertex.uv);
}

@vertex
fn vs_skinned_depth(
    vertex: VertexInput,
    instance: InstanceInput,
    skin: SkinInput,
) -> ShadowOutput {
    let model = model_matrix(instance) * skin_matrix(skin, instance.numbers.x);
    let world = model * vec4<f32>(vertex.position, 1.0);
    return ShadowOutput(globals.view_projection * world, vertex.uv);
}

// Alpha below 0.5 is a hole; uploading a texture moves its cutoff there.
@fragment
fn fs_holes(in: ShadowOutput) {
    if textureSample(base_color, base_color_sampler, in.uv).a < 0.5 {
        discard;
    }
}

fn lit_at(uv: vec2<f32>, depth: f32) -> f32 {
    return textureSampleCompareLevel(shadow_map, shadow_sampler, uv, depth);
}

// How much of the light arrives: 0 in full shadow, 1 without any.
fn light_visibility(world: vec3<f32>, normal: vec3<f32>, facing: f32) -> f32 {
    if globals.shadow.w == 0.0 || facing <= 0.0 {
        return 1.0;
    }
    let texel = globals.shadow.x;
    // The filter below reads up to 2.5 texels away. On a surface at an angle
    // to the light those lie at another depth; looking up a point that far
    // above the surface keeps it from shadowing itself.
    let slope = sqrt(max(1.0 - facing * facing, 0.0));
    let position = world + normal * texel * (0.5 + 3.0 * slope);
    let clip = globals.light_view_projection * vec4<f32>(position, 1.0);
    let edge = max(abs(clip.x), abs(clip.y));
    if edge >= 1.0 || clip.z >= 1.0 {
        return 1.0;
    }
    let depth = clip.z - texel * globals.shadow.z;

    // A 5x5 texel tent filter from 9 bilinear samples.
    let size = globals.shadow.y;
    let at = (clip.xy * vec2<f32>(0.5, -0.5) + 0.5) * size;
    let base = floor(at + 0.5);
    let f = at + 0.5 - base;
    let origin = (base - 0.5) / size;
    let w0 = 4.0 - 3.0 * f;
    let w1 = vec2<f32>(7.0);
    let w2 = 1.0 + 3.0 * f;
    let p0 = ((3.0 - 2.0 * f) / w0 - 2.0) / size;
    let p1 = ((3.0 + f) / w1) / size;
    let p2 = (f / w2 + 2.0) / size;
    var sum = 0.0;
    sum += w0.x * w0.y * lit_at(origin + vec2<f32>(p0.x, p0.y), depth);
    sum += w1.x * w0.y * lit_at(origin + vec2<f32>(p1.x, p0.y), depth);
    sum += w2.x * w0.y * lit_at(origin + vec2<f32>(p2.x, p0.y), depth);
    sum += w0.x * w1.y * lit_at(origin + vec2<f32>(p0.x, p1.y), depth);
    sum += w1.x * w1.y * lit_at(origin + vec2<f32>(p1.x, p1.y), depth);
    sum += w2.x * w1.y * lit_at(origin + vec2<f32>(p2.x, p1.y), depth);
    sum += w0.x * w2.y * lit_at(origin + vec2<f32>(p0.x, p2.y), depth);
    sum += w1.x * w2.y * lit_at(origin + vec2<f32>(p1.x, p2.y), depth);
    sum += w2.x * w2.y * lit_at(origin + vec2<f32>(p2.x, p2.y), depth);
    // Fades out towards the edge of the covered area instead of ending there.
    return mix(sum / 144.0, 1.0, smoothstep(0.8, 1.0, edge));
}

// Light of the sky and of the ground, for a surface that faces this high.
fn hemisphere(height: f32) -> vec3<f32> {
    return mix(globals.ground_light.rgb, globals.sky_light.rgb, 0.5 + 0.5 * height);
}

// How much of the ambient light arrives.
fn openness(in: VertexOutput, strength: f32) -> f32 {
    if globals.tone.z == 0.0 {
        return 1.0;
    }
    return mix(1.0, textureLoad(occlusion, vec2<i32>(in.clip_position.xy), 0).r, strength);
}

fn has_lightmap(in: VertexOutput) -> bool {
    return in.light_kind == LIT_BY_LIGHTMAP && globals.baked.y != 0.0;
}

fn lightmap_light(in: VertexOutput) -> vec3<f32> {
    return textureSampleLevel(lightmap, lightmap_sampler, in.lightmap_uv, 0.0).rgb
        * openness(in, globals.baked.z);
}

fn shade(in: VertexOutput, base: vec3<f32>) -> vec3<f32> {
    let normal = normalize(in.normal);
    let facing = dot(normal, -globals.light_direction.xyz);
    let diffuse = max(facing, 0.0) * light_visibility(in.world, normal, facing);
    var ambient: vec3<f32>;
    if has_lightmap(in) {
        ambient = lightmap_light(in);
    } else if in.light_kind == LIT_BY_CUBE && globals.baked.x != 0.0 {
        ambient = in.ambient * openness(in, 1.0);
    } else {
        ambient = hemisphere(normal.y) * openness(in, 1.0);
    }
    let light = ambient + globals.light_color.rgb * diffuse;
    return finish(in, in.color * base * mix(light, vec3<f32>(1.0), in.glow));
}

fn finish(in: VertexOutput, color: vec3<f32>) -> vec3<f32> {
    // After the tone mapping, so that the colours of sky and fog appear as they
    // were chosen.
    return with_fog(tone_map(color), distance(in.world, globals.camera_position.xyz));
}

// What a detail map says about a place.
struct Detail {
    // To the right and up in the texture.
    lean: vec2<f32>,
    roughness: f32,
    metallic: f32,
}

fn detail_of(texel: vec4<f32>) -> Detail {
    return Detail((texel.xy * 255.0 - 128.0) / 127.0, texel.z, texel.w);
}

fn brightness(color: vec3<f32>) -> f32 {
    return dot(color, vec3<f32>(0.2126, 0.7152, 0.0722));
}

// Like `shade`, with bumps and highlights.
fn shade_detailed(in: VertexOutput, base: vec3<f32>, detail: Detail) -> vec3<f32> {
    let smooth_normal = normalize(in.normal);
    let up = cross(in.normal, in.tangent.xyz) * in.tangent.w;
    let out = sqrt(max(1.0 - dot(detail.lean, detail.lean), 0.0));
    let bumpy = in.tangent.xyz * detail.lean.x + up * detail.lean.y + smooth_normal * out;
    let normal = normalize(bumpy);
    let to_light = -globals.light_direction.xyz;
    let to_eye = normalize(globals.camera_position.xyz - in.world);

    // A bump may face the sun on a side that the sun does not reach.
    let facing = dot(smooth_normal, to_light);
    let sun = max(dot(normal, to_light), 0.0)
        * saturate(facing * 10.0)
        * light_visibility(in.world, smooth_normal, facing);

    // A light map knows only the surface without bumps.
    var ambient: vec3<f32>;
    if has_lightmap(in) {
        ambient = lightmap_light(in);
    } else if in.light_kind == LIT_BY_CUBE && globals.baked.x != 0.0 {
        ambient = cube_light(in.cube_xy, in.cube_z, normal) * openness(in, 1.0);
    } else {
        ambient = hemisphere(normal.y) * openness(in, 1.0);
    }

    let albedo = in.color * base;
    let matte = albedo * (1.0 - detail.metallic) * (ambient + globals.light_color.rgb * sun);

    // Highlight of the sun: GGX with the approximations of Hammon and Schlick.
    // In the unit of the lights a white matte surface has the brightness of
    // the light, so there is no pi.
    let reflecting = mix(vec3<f32>(0.04), albedo, detail.metallic);
    let a = detail.roughness * detail.roughness;
    let half_way = normalize(to_light + to_eye);
    let n_h = saturate(dot(normal, half_way));
    let n_l = saturate(dot(normal, to_light));
    let n_v = max(dot(normal, to_eye), 1e-3);
    let spread = n_h * n_h * (a * a - 1.0) + 1.0;
    let lobe = a * a / (spread * spread);
    let hidden = 0.5 / max(mix(2.0 * n_l * n_v, n_l + n_v, a), 1e-3);
    let grazing = pow(1.0 - saturate(dot(to_light, half_way)), 5.0);
    let mirror = reflecting + (1.0 - reflecting) * grazing;
    let highlight = globals.light_color.rgb * mirror * min(lobe * hidden, 50.0) * sun;

    // There is no picture of the surroundings to reflect. Sky and ground with a
    // horizon that gets sharper on smooth surfaces take its place, as bright as
    // the ambient light here says. Without it metal would be black.
    let mirrored = reflect(-to_eye, normal);
    let horizon = clamp(mirrored.y * mix(4.0, 1.0, detail.roughness), -1.0, 1.0);
    let here = brightness(ambient) / max(brightness(hemisphere(normal.y)), 1e-3);
    // How much a surface reflects in total (Karis 2014).
    let r = detail.roughness * vec4<f32>(-1.0, -0.0275, -0.572, 0.022)
        + vec4<f32>(1.0, 0.0425, 1.04, -0.04);
    let edge = min(r.x * r.x, exp2(-9.28 * n_v)) * r.x + r.y;
    let total = reflecting * (-1.04 * edge + r.z) + (1.04 * edge + r.w);
    let surroundings = hemisphere(horizon) * here * total;

    // Really matte things lose their highlights: a film of light over grass and
    // earth would only make their colours pale, and roughness 1 has to look like
    // a material without detail.
    let shiny = mix(1.0 - pow(detail.roughness, 4.0), 1.0, detail.metallic);
    let light = matte + (highlight + surroundings) * shiny;
    return finish(in, mix(light, albedo, in.glow));
}

fn with_fog(color: vec3<f32>, distance: f32) -> vec3<f32> {
    let part = smoothstep(0.0, 1.0, (distance - globals.fog.x) * globals.fog.y);
    return mix(color, globals.fog_color.rgb, part * globals.fog.z);
}

// The AgX film curve in the approximation by Benjamin Wrensch. Very bright
// colours turn white instead of staying at full saturation, dark ones keep
// their differences.
fn tone_map(color: vec3<f32>) -> vec3<f32> {
    if globals.tone.y == 0.0 {
        return color;
    }
    let to_film = mat3x3<f32>(
        vec3<f32>(0.842479062, 0.042328242, 0.042375655),
        vec3<f32>(0.078433600, 0.878468636, 0.078433600),
        vec3<f32>(0.079223745, 0.079166127, 0.879142974),
    );
    let to_screen = mat3x3<f32>(
        vec3<f32>(1.196879005, -0.052896852, -0.052971636),
        vec3<f32>(-0.098020881, 1.151903130, -0.098043450),
        vec3<f32>(-0.099029744, -0.098961177, 1.151073673),
    );
    // Darkest and brightest light of the film, as powers of two.
    let darkest = -12.47393;
    let brightest = 4.026069;
    let light = to_film * max(color, vec3<f32>(0.0)) * globals.tone.x * EXPOSURE;
    let x = saturate((log2(max(light, vec3<f32>(1e-10))) - darkest) / (brightest - darkest));
    let x2 = x * x;
    let x4 = x2 * x2;
    var film = 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x
        + 0.4298 * x2 + 0.1191 * x - 0.00232;
    // The curve alone looks pale.
    film = pow(max(film, vec3<f32>(0.0)), vec3<f32>(CONTRAST));
    let grey = dot(film, vec3<f32>(0.2126, 0.7152, 0.0722));
    film = grey + (film - grey) * SATURATION;
    return pow(saturate(to_screen * film), vec3<f32>(2.2));
}

// Chosen so that at an exposure of 1 the middle tones stay about as bright and
// as colourful as without tone mapping.
const EXPOSURE: f32 = 1.25;
const CONTRAST: f32 = 1.2;
const SATURATION: f32 = 1.2;

struct SkyOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) direction: vec3<f32>,
}

@vertex
fn vs_sky(@builtin(vertex_index) index: u32) -> SkyOutput {
    let x = f32(i32(index & 1u) * 4 - 1);
    let y = f32(i32(index >> 1u) * 4 - 1);
    let direction = globals.view_forward + globals.view_right * x + globals.view_up * y;
    return SkyOutput(vec4<f32>(x, y, 1.0, 1.0), direction.xyz);
}

@fragment
fn fs_sky(in: SkyOutput) -> @location(0) vec4<f32> {
    let height = normalize(in.direction).y;
    // The horizon is what the fog leaves of everything far away.
    let haze = (1.0 - smoothstep(0.0, 0.3, height)) * globals.fog.z;
    let color = mix(globals.sky_color.rgb, globals.fog_color.rgb, haze);
    return vec4<f32>(color, 1.0);
}

@fragment
fn fs_solid(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(base_color, base_color_sampler, in.uv);
    return vec4<f32>(shade(in, base.rgb), 1.0);
}

@fragment
fn fs_detailed(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(base_color, base_color_sampler, in.uv);
    if globals.detail.x == 0.0 {
        return vec4<f32>(shade(in, base.rgb), 1.0);
    }
    let detail = detail_of(textureSample(detail_map, base_color_sampler, in.uv));
    return vec4<f32>(shade_detailed(in, base.rgb, detail), 1.0);
}

// How much of a layer is seen. Its high parts are ahead of the low ones, but at
// 0 there is nothing of it and at 1 nothing else.
fn height_share(height: f32, cover: f32, relief: f32) -> f32 {
    return smoothstep(0.0, 1.0, cover * (1.0 + 2.0 * relief) + (height * 2.0 - 2.0) * relief);
}

// Bright parts count as high.
fn layer_share(color: vec3<f32>, cover: f32, relief: f32) -> f32 {
    return height_share(sqrt(dot(color, vec3<f32>(0.3, 0.6, 0.1))), cover, relief);
}

@fragment
fn fs_layered(in: VertexOutput) -> @location(0) vec4<f32> {
    var base = textureSample(base_color, base_color_sampler, in.uv).rgb;
    let settings = ground.layers;
    let at_1 = in.uv * settings.x;
    let at_2 = in.uv * settings.z;
    let first = textureSample(layer_1, base_color_sampler, at_1).rgb;
    let second = textureSample(layer_2, base_color_sampler, at_2).rgb;
    if globals.detail.x * ground.metres.w == 0.0 {
        base = mix(base, first, layer_share(first, in.layers.x, settings.y));
        base = mix(base, second, layer_share(second, in.layers.y, settings.w));
        return vec4<f32>(shade(in, base), 1.0);
    }
    let texel_0 = textureSample(detail_map, base_color_sampler, in.uv);
    let texel_1 = textureSample(layer_1_detail, base_color_sampler, at_1);
    let texel_2 = textureSample(layer_2_detail, base_color_sampler, at_2);
    let share_1 = height_share(texel_1.w, in.layers.x, settings.y);
    let share_2 = height_share(texel_2.w, in.layers.y, settings.w);
    base = mix(mix(base, first, share_1), second, share_2);
    let texel = mix(mix(texel_0, texel_1, share_1), texel_2, share_2);
    // The last number is a height here.
    return vec4<f32>(shade_detailed(in, base, detail_of(vec4<f32>(texel.xyz, 0.0))), 1.0);
}

// The alpha becomes the share of the pixel's samples that are drawn. Making its
// slope one pixel wide gives a smooth but not a blurry edge.
fn coverage_of(alpha: f32) -> f32 {
    let slope = max(fwidth(alpha), 1e-4);
    return saturate((alpha - 0.5) / slope + 0.5);
}

@fragment
fn fs_masked(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(base_color, base_color_sampler, in.uv);
    let coverage = coverage_of(base.a);
    if coverage <= 0.0 {
        discard;
    }
    return vec4<f32>(shade(in, base.rgb), coverage);
}

@fragment
fn fs_detailed_masked(in: VertexOutput) -> @location(0) vec4<f32> {
    let base = textureSample(base_color, base_color_sampler, in.uv);
    let detail = detail_of(textureSample(detail_map, base_color_sampler, in.uv));
    let coverage = coverage_of(base.a);
    if coverage <= 0.0 {
        discard;
    }
    if globals.detail.x == 0.0 {
        return vec4<f32>(shade(in, base.rgb), coverage);
    }
    return vec4<f32>(shade_detailed(in, base.rgb, detail), coverage);
}
