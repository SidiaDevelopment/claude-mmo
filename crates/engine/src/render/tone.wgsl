// From light to what the screen shows, and back. Without any bindings: used by
// the final pass, which shows the finished picture, and in front of
// `common.wgsl`, for colours that have to appear exactly as they were chosen.

// Chosen so that at an exposure of 1 the middle tones stay about as bright and
// as colourful as without tone mapping.
const EXPOSURE: f32 = 1.25;
const CONTRAST: f32 = 1.2;
const SATURATION: f32 = 1.2;

// Darkest and brightest light of the film, as powers of two.
const DARKEST: f32 = -12.47393;
const BRIGHTEST: f32 = 4.026069;

// Each is the inverse of the other.
const TO_FILM = mat3x3<f32>(
    vec3<f32>(0.842479062, 0.042328242, 0.042375655),
    vec3<f32>(0.078433600, 0.878468636, 0.078433600),
    vec3<f32>(0.079223745, 0.079166127, 0.879142974),
);
const TO_SCREEN = mat3x3<f32>(
    vec3<f32>(1.196879005, -0.052896852, -0.052971636),
    vec3<f32>(-0.098020881, 1.151903130, -0.098043450),
    vec3<f32>(-0.099029744, -0.098961177, 1.151073673),
);

fn film_curve(x: vec3<f32>) -> vec3<f32> {
    let x2 = x * x;
    let x4 = x2 * x2;
    return 15.5 * x4 * x2 - 40.14 * x4 * x + 31.96 * x4 - 6.868 * x2 * x
        + 0.4298 * x2 + 0.1191 * x - 0.00232;
}

// The AgX film curve in the approximation by Benjamin Wrensch. Very bright
// colours turn white instead of staying at full saturation, dark ones keep
// their differences.
fn film(color: vec3<f32>, exposure: f32) -> vec3<f32> {
    // Not cut off at 0 before this: what `film_light` makes of a strong colour
    // can have a negative part.
    let light = TO_FILM * color * exposure * EXPOSURE;
    let x = saturate((log2(max(light, vec3<f32>(1e-10))) - DARKEST) / (BRIGHTEST - DARKEST));
    // The curve alone looks pale.
    var shown = pow(max(film_curve(x), vec3<f32>(0.0)), vec3<f32>(CONTRAST));
    let grey = dot(shown, vec3<f32>(0.2126, 0.7152, 0.0722));
    shown = grey + (shown - grey) * SATURATION;
    return pow(saturate(TO_SCREEN * shown), vec3<f32>(2.2));
}

// The light that `film` shows as this colour, to less than one step of 8 bits.
fn film_light(color: vec3<f32>, exposure: f32) -> vec3<f32> {
    var shown = TO_FILM * pow(max(color, vec3<f32>(0.0)), vec3<f32>(1.0 / 2.2));
    let grey = dot(shown, vec3<f32>(0.2126, 0.7152, 0.0722));
    shown = grey + (shown - grey) / SATURATION;
    // The film never gets entirely white.
    let y = pow(clamp(shown, vec3<f32>(0.0), vec3<f32>(0.998)), vec3<f32>(1.0 / CONTRAST));
    // The inverse of a smooth step is close; two steps of Newton's method do
    // the rest.
    var x = 0.54 - 0.72 * sin(asin(1.0 - 2.0 * y) / 3.0);
    for (var i = 0; i < 2; i++) {
        let x2 = x * x;
        let slope = 93.0 * x2 * x2 * x - 200.7 * x2 * x2 + 127.84 * x2 * x - 20.604 * x2
            + 0.8596 * x + 0.1191;
        x = saturate(x - (film_curve(x) - y) / slope);
    }
    let light = exp2(x * (BRIGHTEST - DARKEST) + DARKEST);
    return TO_SCREEN * light / (max(exposure, 1e-3) * EXPOSURE);
}
