// Particles: squares that face the camera, blended over the finished scene.
// Compiled after `tone.wgsl`, `common.wgsl` and `sky.wgsl`.

struct ParticleSettings {
    // Of the camera, in metres.
    near: f32,
    far: f32,
    // Size of a pixel at a distance of one metre.
    pixel: f32,
    unused: f32,
}

@group(1) @binding(0) var<uniform> settings: ParticleSettings;
@group(1) @binding(1) var scene_depth: texture_depth_multisampled_2d;
@group(1) @binding(2) var sprites: texture_2d<f32>;
@group(1) @binding(3) var sprite_sampler: sampler;

// Whether the pipeline is for a frame with local lights.
override LAMPS: bool = false;

const COLUMNS: f32 = 4.0;
const ROWS: f32 = 7.0;

struct ParticleInput {
    @location(0) place: vec4<f32>,
    @location(1) trail: vec4<f32>,
    @location(2) color: vec4<f32>,
    // Picture, how much it is lit, 1 if it only adds light, softness.
    @location(3) kind: vec4<f32>,
}

struct ParticleOutput {
    @builtin(position) clip_position: vec4<f32>,
    @location(0) uv: vec2<f32>,
    // From the middle, -1 to 1, to the right and up on the screen.
    @location(1) across: vec2<f32>,
    @location(2) @interpolate(flat) color: vec4<f32>,
    // Metres along the line of sight's axis, and from the camera.
    @location(3) @interpolate(flat) distances: vec2<f32>,
    @location(4) @interpolate(flat) kind: vec3<f32>,
    // The middle, in the world.
    @location(5) @interpolate(flat) middle: vec3<f32>,
    // Of local lights.
    @location(6) lamps: vec3<f32>,
    // Where the picture after this one is, and how much of it is seen already.
    @location(7) next: vec3<f32>,
}

@vertex
fn vs_particle(@builtin(vertex_index) index: u32, in: ParticleInput) -> ParticleOutput {
    let right = normalize(globals.view_right.xyz);
    let up = normalize(globals.view_up.xyz);
    let from_camera = in.place.xyz - globals.camera_position.xyz;
    let depth = dot(from_camera, globals.view_forward.xyz);

    // Two triangles.
    let corner = vec2<f32>(
        select(-1.0, 1.0, index == 1u || index == 2u || index == 4u),
        select(-1.0, 1.0, index == 2u || index == 4u || index == 5u),
    );
    // Smaller than a pixel it would flicker; it gets fainter instead.
    let size = max(in.place.w, settings.pixel * max(depth, 0.0) * 1.5);
    let share = in.place.w / max(size, 1e-6);
    let trail = vec2<f32>(dot(in.trail.xyz, right), dot(in.trail.xyz, up));
    let long = length(trail);
    var axis = vec2<f32>(-sin(in.trail.w), cos(in.trail.w));
    var faint = share * share;
    if long > 1e-4 {
        axis = trail / long;
        faint = share;
    }
    let offset = vec2<f32>(axis.y, -axis.x) * corner.x * size * 0.5
        + axis * corner.y * (size + long) * 0.5;

    var out: ParticleOutput;
    let world = in.place.xyz + right * offset.x + up * offset.y;
    out.clip_position = globals.view_projection * vec4<f32>(world, 1.0);
    // The number of the picture, and how far it is on the way to the next one.
    let number = floor(in.kind.x);
    let in_picture = vec2<f32>(corner.x, -corner.y) * 0.5 + 0.5;
    let picture = vec2<f32>(number % COLUMNS, floor(number / COLUMNS));
    let next = vec2<f32>((number + 1.0) % COLUMNS, floor((number + 1.0) / COLUMNS));
    out.uv = (picture + in_picture) / vec2<f32>(COLUMNS, ROWS);
    out.next = vec3<f32>((next + in_picture) / vec2<f32>(COLUMNS, ROWS), in.kind.x - number);
    out.across = vec2<f32>(axis.y, -axis.x) * corner.x + axis * corner.y;
    out.color = vec4<f32>(in.color.rgb, in.color.a * faint);
    out.distances = vec2<f32>(depth, length(from_camera));
    out.kind = in.kind.yzw;
    out.middle = in.place.xyz;
    // For each corner: enough for something without a clear shape.
    if in.kind.y > 0.0 && LAMPS {
        let normal = normalize(
            (right * out.across.x + up * out.across.y) * 0.8 - globals.view_forward.xyz,
        );
        let corner = in.place.xyz + (right * offset.x + up * offset.y) * 0.6;
        out.lamps = local_light_soft(corner, in.place.xyz, normal, 0.5, false);
    }
    return out;
}

// The light on a soft ball, about as much as a surface there would get.
fn particle_light(across: vec2<f32>) -> vec3<f32> {
    let out = sqrt(max(1.0 - dot(across, across), 0.0));
    let normal = normalize(
        normalize(globals.view_right.xyz) * across.x + normalize(globals.view_up.xyz) * across.y
            - globals.view_forward.xyz * (out + 0.3),
    );
    // Light gets through, so that the dark side is not dark.
    let sun = saturate(dot(normal, -globals.light_direction.xyz) * 0.5 + 0.5);
    return ambient_from(normal) + globals.light_color.rgb * sun * 0.8;
}

@fragment
fn fs_particle(in: ParticleOutput) -> @location(0) vec4<f32> {
    let this_one = textureSample(sprites, sprite_sampler, in.uv).r;
    let next_one = textureSample(sprites, sprite_sampler, in.next.xy).r;
    var alpha = in.color.a * mix(this_one, next_one, in.next.z);
    let softness = in.kind.z;
    if softness > 0.0 {
        let d = textureLoad(scene_depth, vec2<i32>(in.clip_position.xy), 0);
        let behind = settings.near * settings.far
            / (settings.far - d * (settings.far - settings.near));
        alpha *= saturate((behind - in.distances.x) / softness);
    }
    // Not suddenly in the face.
    alpha *= saturate((in.distances.x - settings.near) * 2.0);
    if alpha <= 0.0 {
        discard;
    }
    var color = in.color.rgb;
    if in.kind.x > 0.0 {
        if LAMPS {
            let light = particle_light(in.across) + in.lamps;
            color *= mix(vec3<f32>(1.0), light, in.kind.x);
        } else {
            color *= mix(vec3<f32>(1.0), particle_light(in.across), in.kind.x);
        }
    }
    if in.kind.y > 0.5 {
        // The fog hides its light, but has no light of its own to add here.
        var hidden = fog_part(in.distances.y);
        if has_sky() {
            hidden = sky_fog_share(in.middle, in.distances.y);
        }
        return vec4<f32>(color * alpha * (1.0 - hidden), 0.0);
    }
    if has_sky() {
        return vec4<f32>(with_sky_fog(color, in.middle) * alpha, alpha);
    }
    return vec4<f32>(with_fog(color, in.distances.y) * alpha, alpha);
}
