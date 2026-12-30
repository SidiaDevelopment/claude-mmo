// What arrives in each cell of a place from all lamps that stand still; see `baked.rs`.

struct Place {
    // Lowest corner; side of a cell in metres.
    low: vec4<f32>,
    // Cells along x, z and y; how many lamps.
    count: vec4<u32>,
    // The first row (along z) to do now; nothing; the first lamp of the second group; how
    // many groups there are. Their cells are above each other.
    piece: vec4<u32>,
}

struct Lamp {
    // Where it is; 1 / radius.
    place: vec4<f32>,
    // Size, squared; intensity; nearest and farthest depth of its maps.
    numbers: vec4<f32>,
}

@group(0) @binding(0) var<uniform> place: Place;
@group(0) @binding(1) var<storage, read> lamps: array<Lamp>;
// Six for each lamp.
@group(0) @binding(2) var maps: texture_depth_2d_array;
@group(0) @binding(3) var compare: sampler_comparison;
@group(0) @binding(4) var result: texture_storage_3d<rgba16float, write>;

// `UNSEEN` in `lights.wgsl`, as a part of what a lantern gives at one metre.
const UNSEEN: f32 = 0.0005;

// 1 if nothing is between a lamp and what is this way from it. The sides are in the order
// of `SIDES`.
fn arrives(lamp: u32, way: vec3<f32>) -> f32 {
    let size = abs(way);
    var side = 0u;
    var ahead = vec3<f32>(0.0);
    var up = vec3<f32>(0.0, 1.0, 0.0);
    if size.x >= size.y && size.x >= size.z {
        side = select(0u, 1u, way.x < 0.0);
        ahead.x = sign(way.x);
    } else if size.y >= size.z {
        side = select(2u, 3u, way.y < 0.0);
        ahead.y = sign(way.y);
        up = vec3<f32>(0.0, 0.0, 1.0);
    } else {
        side = select(4u, 5u, way.z < 0.0);
        ahead.z = sign(way.z);
    }
    let depth = dot(way, ahead);
    let near = lamps[lamp].numbers.z;
    let far = lamps[lamp].numbers.w;
    if depth <= near {
        return 1.0;
    }
    let at = vec2<f32>(dot(way, cross(ahead, up)), -dot(way, up)) / depth;
    let z = far / (far - near) * (1.0 - near / depth);
    return textureSampleCompareLevel(maps, compare, at * 0.5 + 0.5, lamp * 6u + side, z);
}

@compute @workgroup_size(4, 4, 4)
fn cs_lamps(@builtin(global_invocation_id) here: vec3<u32>) {
    let id = here + vec3<u32>(0u, place.piece.x, 0u);
    if any(id >= place.count.xyz) {
        return;
    }
    let cell = place.low.w;
    let middle = place.low.xyz + (vec3<f32>(id.xzy) + 0.5) * cell;
    var sums = array<vec4<f32>, 2>();
    for (var i = 0u; i < place.count.w; i++) {
        let lamp = lamps[i];
        let way = middle - lamp.place.xyz;
        let squared = dot(way, way);
        let distance = max(sqrt(squared), 1e-3);
        // As `ray_to` in `lights.wgsl`.
        let part = distance * lamp.place.w;
        let left = saturate(1.0 - part * part * part * part);
        let arriving = lamp.numbers.y * left * left * (1.0 + lamp.numbers.x)
            / (squared + lamp.numbers.x);
        // As `worth` there, for a lantern.
        let amount = arriving * saturate(arriving / UNSEEN - 1.0);
        if amount <= 0.0 {
            continue;
        }
        // A bit closer to the lamp: the cell that a surface goes through has its middle
        // behind the surface as often as in front of it, and would be black.
        let closer = max(1.0 - 0.6 * cell / distance, 0.0);
        var open = 0.0;
        for (var corner = 0u; corner < 8u; corner++) {
            let aside = vec3<f32>(vec3<u32>(corner & 1u, (corner >> 1u) & 1u, corner >> 2u)) - 0.5;
            open += arrives(i, way * closer + aside * 0.5 * cell);
        }
        sums[select(0u, 1u, i >= place.piece.z)] += vec4<f32>(-way / distance, 1.0) * amount * open / 8.0;
    }
    textureStore(result, id, sums[0]);
    if place.piece.w > 1u {
        textureStore(result, id + vec3<u32>(0u, 0u, place.count.z), sums[1]);
    }
}
