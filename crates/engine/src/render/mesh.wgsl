struct Globals {
    view_projection: mat4x4<f32>,
    // Direction the light travels in, normalised.
    light_direction: vec4<f32>,
    light_color: vec4<f32>,
    ambient: vec4<f32>,
}

@group(0) @binding(0) var<uniform> globals: Globals;

struct VertexInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
}

struct InstanceInput {
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
    @location(8) normal_0: vec3<f32>,
    @location(9) normal_1: vec3<f32>,
    @location(10) normal_2: vec3<f32>,
    @location(11) tint: vec4<f32>,
}

struct VertexOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) normal: vec3<f32>,
    @location(1) color: vec3<f32>,
}

@vertex
fn vs_main(vertex: VertexInput, instance: InstanceInput) -> VertexOutput {
    let model = mat4x4<f32>(instance.model_0, instance.model_1, instance.model_2, instance.model_3);
    let normals = mat3x3<f32>(instance.normal_0, instance.normal_1, instance.normal_2);
    var out: VertexOutput;
    out.clip_position = globals.view_projection * model * vec4<f32>(vertex.position, 1.0);
    out.normal = normals * vertex.normal;
    out.color = vertex.color.rgb * instance.tint.rgb;
    return out;
}

@fragment
fn fs_main(in: VertexOutput) -> @location(0) vec4<f32> {
    let normal = normalize(in.normal);
    let diffuse = max(dot(normal, -globals.light_direction.xyz), 0.0);
    // Surfaces facing the sky get more ambient light than those facing the
    // ground; otherwise everything in shadow is one flat colour.
    let ambient = globals.ambient.rgb * (0.75 + 0.25 * normal.y);
    let light = ambient + globals.light_color.rgb * diffuse;
    return vec4<f32>(in.color * light, 1.0);
}
