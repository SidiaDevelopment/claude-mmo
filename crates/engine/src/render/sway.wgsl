// Meshes that move in the wind; see `sway.rs`. Behind `mesh.wgsl`.
//
// What the shader has to know is in the place of a joint matrix, which these
// meshes do not have:
//   0: wind, 1: gusts, as in `GrassScene`
//   2: height of the root in the model, 1 / height above it, strength times
//      height, stiffness
//   3: flutter in metres, translucency, metres that light gets through

fn swayed(vertex: VertexInput, instance: InstanceInput) -> vec4<f32> {
    let settings = palette[instance.first_joint];
    let model = model_matrix(instance);
    let world = model * vec4<f32>(vertex.position, 1.0);
    let form = settings[2];
    let part = saturate((vertex.position.y - form.x) * form.y);
    if part <= 0.0 {
        return world;
    }
    let root = model[3].xz;
    let scale = length(model[1].xyz);
    let random = fract(dot(root, vec2<f32>(0.731, 0.417)));
    let amount = pow(part, form.w);
    let push = wind_push(root, random, settings[0], settings[1]);
    let bend = push * form.z * scale * amount;
    // It leans over instead of getting longer.
    let lower = 0.5 * dot(bend, bend) / max((world.y - model[3].y) - form.x * scale, 0.1);
    // Neighbouring leaves tremble nearly alike, so nothing tears. Whole multiples
    // of the angle, as in `wind_push`.
    let place = dot(vertex.position, vec3<f32>(2.1, 1.7, 2.6)) + random * 6.2831853;
    let angle = settings[0].w;
    let tremble = vec3<f32>(
        sin(angle * 4.0 + place),
        0.6 * sin(angle * 5.0 + place * 1.7),
        sin(angle * 3.0 - place * 1.3),
    ) * settings[3].x * scale * min(settings[0].z * 2.0, 1.5) * sqrt(part);
    return world + vec4<f32>(bend.x, -lower, bend.y, 0.0) + vec4<f32>(tremble, 0.0);
}

@vertex
fn vs_sway(vertex: VertexInput, instance: InstanceInput) -> VertexOutput {
    var out = shade_vertex(vertex, instance, model_matrix(instance));
    let world = swayed(vertex, instance);
    out.world = world.xyz;
    out.clip_position = globals.view_projection * world;
    // These have no layers.
    out.layers = palette[instance.first_joint][3].yz;
    return out;
}

@vertex
fn vs_sway_shadow(vertex: VertexInput, instance: InstanceInput) -> ShadowOutput {
    return ShadowOutput(globals.light_view_projection * swayed(vertex, instance), vertex.uv);
}

@vertex
fn vs_sway_depth(vertex: VertexInput, instance: InstanceInput) -> ShadowOutput {
    return ShadowOutput(globals.view_projection * swayed(vertex, instance), vertex.uv);
}

// Light of the sun that comes through the leaves, when they are between it and
// the eye.
fn shine_through(in: VertexOutput) -> f32 {
    let to_light = -globals.light_direction.xyz;
    let from_eye = normalize(in.world - globals.camera_position.xyz);
    let amount = pow(saturate(dot(from_eye, to_light)), 4.0) * 0.6 * in.layers.x;
    if amount < 0.004 {
        return 0.0;
    }
    // The side that is seen lies in the shadow of the leaves behind it, so the
    // shadow is looked up closer to the sun.
    return amount * thin_visibility(in.world + to_light * in.layers.y);
}
