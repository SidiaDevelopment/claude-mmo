// First step of `surroundings.rs`: the triangles of a place are drawn from three
// sides, each from the one that it faces most, and every pixel adds its piece of
// surface to the cell that it lies in. What comes out is, for each cell, how
// much surface faces in each of six directions, and its colour.

struct Place {
    // Lowest corner; side of a cell in metres.
    low: vec4<f32>,
    // Number of cells along x, z and y; the axis along which is looked: 0 x, 1 y,
    // 2 z.
    cells: vec4<u32>,
}

// Six sides, three colours, the whole surface.
const PER_CELL: u32 = 10u;
// Surface of one side of a cell. A cell with a lot of leaves has a few hundred
// times that, which still fits.
const WHOLE: f32 = 4096.0;
// Pixels along a side of a cell; the same is in `surroundings.rs`.
const PIXELS: f32 = 3.0;

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var<storage, read_write> sums: array<atomic<u32>>;
@group(1) @binding(0) var base_color: texture_2d<f32>;
@group(1) @binding(1) var base_color_sampler: sampler;
@group(1) @binding(3) var layer_1: texture_2d<f32>;
@group(1) @binding(4) var layer_2: texture_2d<f32>;

struct GroundSettings {
    // Scale and relief of the first layer and of the second one.
    layers: vec4<f32>,
}

@group(1) @binding(7) var<uniform> ground: GroundSettings;

struct SolidInput {
    @location(0) position: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec4<f32>,
    @location(12) uv: vec2<f32>,
    @location(4) model_0: vec4<f32>,
    @location(5) model_1: vec4<f32>,
    @location(6) model_2: vec4<f32>,
    @location(7) model_3: vec4<f32>,
    @location(8) tint: vec4<f32>,
}

struct SolidOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) world: vec3<f32>,
    @location(1) normal: vec3<f32>,
    @location(2) color: vec3<f32>,
    @location(3) uv: vec2<f32>,
    @location(4) layers: vec2<f32>,
}

fn stand(in: SolidInput, layers: vec2<f32>) -> SolidOutput {
    let model = mat4x4<f32>(in.model_0, in.model_1, in.model_2, in.model_3);
    let normals = mat3x3<f32>(
        cross(model[1].xyz, model[2].xyz),
        cross(model[2].xyz, model[0].xyz),
        cross(model[0].xyz, model[1].xyz),
    );
    let world = (model * vec4<f32>(in.position, 1.0)).xyz;
    let at = (world - place.low.xyz) / (place.low.w * vec3<f32>(place.cells.xzy));
    var seen = at.xz;
    if place.cells.w == 0u {
        seen = at.zy;
    } else if place.cells.w == 2u {
        seen = at.xy;
    }
    var out: SolidOutput;
    out.clip_position = vec4<f32>(seen * 2.0 - 1.0, 0.5, 1.0);
    out.world = world;
    out.normal = normals * in.normal;
    out.color = in.color.rgb * in.tint.rgb;
    out.uv = in.uv;
    out.layers = layers;
    return out;
}

@vertex
fn vs_solid(in: SolidInput) -> SolidOutput {
    return stand(in, vec2<f32>(0.0));
}

@vertex
fn vs_solid_ground(in: SolidInput, @location(10) layers: vec2<f32>) -> SolidOutput {
    return stand(in, layers);
}

fn add(in: SolidOutput, across: vec3<f32>, color: vec3<f32>, both_sides: bool) {
    let size = length(across);
    if size <= 0.0 {
        return;
    }
    // Which side of it is the front is said by the normal of the mesh.
    let face = across / size * select(1.0, -1.0, dot(across, in.normal) < 0.0);
    let facing = abs(face);
    let axis = place.cells.w;
    let most = max(facing.x, max(facing.y, facing.z));
    // Another side sees it better.
    if facing[axis] < most || (axis > 0u && facing[0] == most) || (axis > 1u && facing[1] == most) {
        return;
    }
    // A surface exactly between two cells belongs to the one behind it.
    let inside = in.world - face * place.low.w * 0.02;
    let cell = vec3<i32>(floor((inside - place.low.xyz) / place.low.w)).xzy;
    if any(cell < vec3<i32>(0)) || any(cell >= vec3<i32>(place.cells.xyz)) {
        return;
    }
    let at = vec3<u32>(cell);
    let first = (at.x + place.cells.x * (at.y + place.cells.y * at.z)) * PER_CELL;
    let area = WHOLE / (PIXELS * PIXELS * most);
    for (var i = 0u; i < 3u; i++) {
        let part = area * facing[i];
        if both_sides {
            atomicAdd(&sums[first + i * 2u], u32(part * 0.5 + 0.5));
            atomicAdd(&sums[first + i * 2u + 1u], u32(part * 0.5 + 0.5));
        } else {
            let back = u32(face[i] < 0.0);
            atomicAdd(&sums[first + i * 2u + back], u32(part + 0.5));
        }
        atomicAdd(&sums[first + 6u + i], u32(area * saturate(color[i]) + 0.5));
    }
    atomicAdd(&sums[first + 9u], u32(area + 0.5));
}

@fragment
fn fs_solid(in: SolidOutput) {
    let across = cross(dpdx(in.world), dpdy(in.world));
    let base = textureSample(base_color, base_color_sampler, in.uv).rgb;
    add(in, across, base * in.color, false);
}

@fragment
fn fs_solid_masked(in: SolidOutput) {
    let across = cross(dpdx(in.world), dpdy(in.world));
    let base = textureSample(base_color, base_color_sampler, in.uv);
    if base.a >= 0.5 {
        add(in, across, base.rgb * in.color, true);
    }
}

@fragment
fn fs_solid_ground(in: SolidOutput) {
    let across = cross(dpdx(in.world), dpdy(in.world));
    let base = textureSample(base_color, base_color_sampler, in.uv).rgb;
    let first = textureSample(layer_1, base_color_sampler, in.uv * ground.layers.x).rgb;
    let second = textureSample(layer_2, base_color_sampler, in.uv * ground.layers.z).rgb;
    let mixed = mix(mix(base, first, saturate(in.layers.x)), second, saturate(in.layers.y));
    add(in, across, mixed * in.color, false);
}
