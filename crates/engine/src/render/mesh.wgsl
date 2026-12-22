struct Globals {
    view_projection: mat4x4<f32>,
    light_view_projection: mat4x4<f32>,
    // Direction the light travels in, normalised.
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
    // Texel size in metres, texels per side, 1 / depth range, 1 if enabled.
    shadow: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;
// Joint matrices of all animated instances.
@group(0) @binding(1) var<storage, read> palette: array<mat4x4<f32>>;
@group(1) @binding(0) var shadow_map: texture_depth_2d;
@group(1) @binding(1) var shadow_sampler: sampler_comparison;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(3) glow: f32,
}

struct InstanceInput {
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
    @location(8) tint: vec4<f32>,
    @location(9) first_joint: u32,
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

fn shade_vertex(vertex: VertexInput, tint: vec4<f32>, model: mat4x4<f32>) -> VertexOutput {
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
    out.color = vertex.color.rgb * tint.rgb;
    out.glow = vertex.glow;
    return out;
}

@vertex
fn vs_fixed(vertex: VertexInput, instance: InstanceInput) -> VertexOutput {
    return shade_vertex(vertex, instance.tint, model_matrix(instance));
}

@vertex
fn vs_skinned(vertex: VertexInput, instance: InstanceInput, skin: SkinInput) -> VertexOutput {
    let model = model_matrix(instance) * skin_matrix(skin, instance.first_joint);
    return shade_vertex(vertex, instance.tint, model);
}

@vertex
fn vs_fixed_shadow(vertex: VertexInput, instance: InstanceInput) -> @builtin(position) vec4<f32> {
    return globals.light_view_projection * model_matrix(instance) * vec4<f32>(vertex.position, 1.0);
}

@vertex
fn vs_skinned_shadow(
    vertex: VertexInput,
    instance: InstanceInput,
    skin: SkinInput,
) -> @builtin(position) vec4<f32> {
    let model = model_matrix(instance) * skin_matrix(skin, instance.first_joint);
    return globals.light_view_projection * model * vec4<f32>(vertex.position, 1.0);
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

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let facing = dot(normal, -globals.light_direction.xyz);
    let diffuse = max(facing, 0.0) * light_visibility(in.world, normal, facing);
    // Surfaces facing the sky get more ambient light than those facing the
    // ground; otherwise everything in shadow is one flat colour.
    let ambient = globals.ambient.rgb * (0.75 + 0.25 * normal.y);
    let light = ambient + globals.light_color.rgb * diffuse;
    return vec4<f32>(in.color * mix(light, vec3<f32>(1.0), in.glow), 1.0);
}
