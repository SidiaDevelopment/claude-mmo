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
    // Distance at which the displacement begins to fade, 1 / (end - start); how
    // far the uv gets in a metre if the second layer is for steep ground, else 0.
    fade: vec4<f32>,
}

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

// Whether the pipeline is for meshes with sway. Otherwise nothing is left of
// `shine_through`.
override SWAYS: bool = false;

// More light of the sun than what falls on the surface.
fn sun_through(in: VertexOutput) -> f32 {
    if SWAYS {
        return shine_through(in);
    }
    return 0.0;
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
        * (openness(in, globals.baked.z) * globals.detail.z);
}

fn shade(in: VertexOutput, dry: vec3<f32>) -> vec3<f32> {
    let normal = normalize(in.normal);
    let base = wet_color(dry, in.world, normal);
    let facing = dot(normal, -globals.light_direction.xyz);
    let diffuse = max(facing, 0.0) * light_visibility(in.world, normal, facing);
    var ambient: vec3<f32>;
    if has_lightmap(in) {
        ambient = lightmap_light(in);
    } else if in.light_kind == LIT_BY_CUBE && globals.baked.x != 0.0 {
        ambient = in.ambient * (openness(in, 1.0) * globals.detail.z);
    } else {
        ambient = ambient_from(normal) * openness(in, 1.0);
    }
    var light = ambient + globals.light_color.rgb * (diffuse + sun_through(in));
    if has_local_lights() {
        light += local_light(in.world, normal);
    }
    return finish(in, in.color * base * mix(light, vec3<f32>(glow_strength(in)), min(in.glow, 1.0)));
}

// More than 1 is brighter than white; `Vertex::glow` can add to it.
fn glow_strength(in: VertexOutput) -> f32 {
    return max(in.glow, 1.0) * globals.tone.w;
}

fn finish(in: VertexOutput, color: vec3<f32>) -> vec3<f32> {
    // Light: the final pass does the tone mapping.
    let shown = show_cascade(with_wetness(color, in.world, in.normal), in.world);
    if has_sky() {
        return with_sky_fog(shown, in.world);
    }
    return with_fog(shown, distance(in.world, globals.camera_position.xyz));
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
fn shade_detailed(in: VertexOutput, dry: vec3<f32>, dry_detail: Detail) -> vec3<f32> {
    let smooth_normal = normalize(in.normal);
    let base = wet_color(dry, in.world, smooth_normal);
    var detail = dry_detail;
    let up = cross(in.normal, in.tangent.xyz) * in.tangent.w;
    let out = sqrt(max(1.0 - dot(detail.lean, detail.lean), 0.0));
    let bumpy = in.tangent.xyz * detail.lean.x + up * detail.lean.y + smooth_normal * out;
    let wet = wet_surface(normalize(bumpy), smooth_normal, detail.roughness, in.world);
    detail.roughness = wet.roughness;
    let normal = wet.normal;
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
        ambient = cube_light(in.cube_xy, in.cube_z, normal)
            * (openness(in, 1.0) * globals.detail.z);
    } else {
        ambient = ambient_from(normal) * openness(in, 1.0);
    }

    let albedo = in.color * base;
    let matte = albedo * (1.0 - detail.metallic) * (ambient + globals.light_color.rgb * (sun + sun_through(in)));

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

    // Without a calculated sky there is no picture of the surroundings. Sky and ground with a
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
    var surroundings = hemisphere(horizon) * here * total;
    if has_sky() {
        surroundings = sky_reflection(mirrored, detail.roughness, normal, ambient) * total;
    }

    // Really matte things lose their highlights: a film of light over grass and
    // earth would only make their colours pale, and roughness 1 has to look like
    // a material without detail.
    let shiny = mix(1.0 - pow(detail.roughness, 4.0), 1.0, detail.metallic);
    var light = matte + (highlight + surroundings) * shiny;
    if has_local_lights() {
        let lamps = local_light_detailed(
            in.world,
            smooth_normal,
            normal,
            to_eye,
            reflecting,
            detail.roughness,
        );
        light += albedo * (1.0 - detail.metallic) * lamps.matte + lamps.highlight * shiny;
    }
    return finish(in, mix(light, albedo * glow_strength(in), min(in.glow, 1.0)));
}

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
    return vec4<f32>(shown_as(color), 1.0);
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

// The second layer on steep ground, laid on from two sides.
struct Cliff {
    // Where in the texture, seen along z and along x.
    along_z: vec2<f32>,
    along_x: vec2<f32>,
    // Which way the texture runs in both: right with x, right with z.
    ways: vec2<f32>,
    // How much of the second one is seen.
    share: f32,
    // Level along the ground: to the right in the texture.
    level: vec3<f32>,
}

fn cliff_at(world: vec3<f32>, normal: vec3<f32>, scale: f32) -> Cliff {
    let place = world * scale;
    let side = select(vec2<f32>(-1.0), vec2<f32>(1.0), normal.xz >= vec2<f32>(0.0));
    // Mostly the side that it faces, or both would be blurred.
    let facing = abs(normal.xz);
    let share = smoothstep(0.35, 0.65, facing.x / max(facing.x + facing.y, 1e-4));
    let level = vec3<f32>(normal.z, 0.0, -normal.x) / max(length(normal.xz), 1e-4);
    return Cliff(
        vec2<f32>(place.x * side.y, -place.y),
        vec2<f32>(-place.z * side.x, -place.y),
        vec2<f32>(side.y, -side.x),
        share,
        level,
    );
}

fn on_cliff(texture: texture_2d<f32>, cliff: Cliff, across: vec4<f32>, down: vec4<f32>) -> vec4<f32> {
    let z = vec2<f32>(cliff.ways.x, -1.0);
    let x = vec2<f32>(cliff.ways.y, -1.0);
    var color = vec4<f32>(0.0);
    if cliff.share < 1.0 {
        color = textureSampleGrad(
            texture, base_color_sampler, cliff.along_z, across.xy * z, down.xy * z,
        ) * (1.0 - cliff.share);
    }
    if cliff.share > 0.0 {
        color += textureSampleGrad(
            texture, base_color_sampler, cliff.along_x, across.zy * x, down.zy * x,
        ) * cliff.share;
    }
    return color;
}

// A bump in the cliff's directions, in those of the other textures.
fn turned_to(in: VertexOutput, cliff: Cliff, texel: vec4<f32>) -> vec4<f32> {
    let lean = (texel.xy * 255.0 - 128.0) / 127.0;
    let normal = normalize(in.normal);
    let world = cliff.level * lean.x + cross(normal, cliff.level) * lean.y;
    let up = cross(normal, in.tangent.xyz) * in.tangent.w;
    let turned = vec2<f32>(dot(world, in.tangent.xyz), dot(world, up));
    return vec4<f32>((turned * 127.0 + 128.0) / 255.0, texel.zw);
}

@fragment
fn fs_layered(in: VertexOutput) -> @location(0) vec4<f32> {
    let settings = ground.layers;
    let at_1 = in.uv * settings.x;
    let at_2 = in.uv * settings.z;
    // Without any cover there is nothing of a layer, and with all of it nothing
    // of what lies below. That is so for most of the ground, and reading all six
    // textures is half of what it costs. In a branch the size on the screen has
    // to be given.
    let has_0 = in.layers.x < 1.0 && in.layers.y < 1.0;
    let has_1 = in.layers.x > 0.0 && in.layers.y < 1.0;
    let has_2 = in.layers.y > 0.0;
    let right = dpdx(in.uv);
    let down = dpdy(in.uv);
    let steep = ground.fade.z * settings.z;
    let steep_right = dpdx(in.world).xyzy * steep;
    let steep_down = dpdy(in.world).xyzy * steep;
    var cliff: Cliff;
    if has_2 && steep > 0.0 {
        cliff = cliff_at(in.world, in.normal, steep);
    }
    var base = vec3<f32>(0.0);
    var first = vec3<f32>(0.0);
    var second = vec3<f32>(0.0);
    if has_0 {
        base = textureSampleGrad(base_color, base_color_sampler, in.uv, right, down).rgb;
    }
    if has_1 {
        let size = settings.x;
        first = textureSampleGrad(layer_1, base_color_sampler, at_1, right * size, down * size).rgb;
    }
    if has_2 && steep > 0.0 {
        second = on_cliff(layer_2, cliff, steep_right, steep_down).rgb;
    } else if has_2 {
        let size = settings.z;
        second = textureSampleGrad(layer_2, base_color_sampler, at_2, right * size, down * size).rgb;
    }
    if globals.detail.x * ground.metres.w == 0.0 {
        base = mix(base, first, layer_share(first, in.layers.x, settings.y));
        base = mix(base, second, layer_share(second, in.layers.y, settings.w));
        return vec4<f32>(shade(in, base), 1.0);
    }
    var texel_0 = vec4<f32>(0.0);
    var texel_1 = vec4<f32>(0.0);
    var texel_2 = vec4<f32>(0.0);
    if has_0 {
        texel_0 = textureSampleGrad(detail_map, base_color_sampler, in.uv, right, down);
    }
    if has_1 {
        let size = settings.x;
        texel_1 = textureSampleGrad(layer_1_detail, base_color_sampler, at_1, right * size, down * size);
    }
    if has_2 && steep > 0.0 {
        texel_2 = turned_to(in, cliff, on_cliff(layer_2_detail, cliff, steep_right, steep_down));
    } else if has_2 {
        let size = settings.z;
        texel_2 = textureSampleGrad(layer_2_detail, base_color_sampler, at_2, right * size, down * size);
    }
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
