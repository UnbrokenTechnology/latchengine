// 3D grains as shaded sphere impostors (one camera-facing quad per grain),
// plus plain lines for the box edges. Used by poc5_grain_video and
// poc6_locked_sleep.

struct Uniforms {
    view : mat4x4<f32>,
    proj : mat4x4<f32>,
}

@group(0) @binding(0)
var<uniform> u : Uniforms;

struct GrainOut {
    @builtin(position) clip : vec4<f32>,
    @location(0) uv : vec2<f32>,
    @location(1) color : vec3<f32>,
}

// Snapshot positions are engine units / 8; the scene is drawn in diameters
// (2,000 units).
const SNAPSHOT_TO_DIAMETERS : f32 = 8.0 / 2000.0;
const RADIUS : f32 = 0.5;

// 0 = asleep, 255 = fired grain, 1..254 = awake, by speed, 256 = locked in a
// moving cluster.
fn grain_color(code : i32) -> vec3<f32> {
    if code == 0 {
        return vec3<f32>(0.22, 0.42, 0.85);
    }
    if code == 255 {
        return vec3<f32>(1.0, 0.12, 0.10);
    }
    if code == 256 {
        return vec3<f32>(0.16, 0.80, 0.42);
    }
    let t = f32(code - 1) / 253.0;
    return mix(vec3<f32>(0.70, 0.40, 0.16), vec3<f32>(1.0, 0.93, 0.45), t);
}

@vertex
fn vs_grain(@builtin(vertex_index) vi : u32, @location(0) grain : vec4<i32>) -> GrainOut {
    var corners = array<vec2<f32>, 6>(
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, -1.0), vec2<f32>(1.0, 1.0),
        vec2<f32>(-1.0, -1.0), vec2<f32>(1.0, 1.0), vec2<f32>(-1.0, 1.0),
    );
    let corner = corners[vi];
    let center = u.view * vec4<f32>(vec3<f32>(grain.xyz) * SNAPSHOT_TO_DIAMETERS, 1.0);
    var out : GrainOut;
    out.clip = u.proj * (center + vec4<f32>(corner * RADIUS, 0.0, 0.0));
    out.uv = corner;
    out.color = grain_color(grain.w);
    return out;
}

@fragment
fn fs_grain(input : GrainOut) -> @location(0) vec4<f32> {
    let r2 = dot(input.uv, input.uv);
    if r2 > 1.0 {
        discard;
    }
    let normal = vec3<f32>(input.uv, sqrt(1.0 - r2));
    let light = normalize(vec3<f32>(0.4, 0.7, 0.6));
    let shade = 0.30 + 0.75 * max(dot(normal, light), 0.0);
    return vec4<f32>(input.color * shade, 1.0);
}

@vertex
fn vs_line(@location(0) position : vec3<f32>) -> @builtin(position) vec4<f32> {
    return u.proj * u.view * vec4<f32>(position, 1.0);
}

@fragment
fn fs_line() -> @location(0) vec4<f32> {
    return vec4<f32>(0.45, 0.50, 0.58, 1.0);
}
