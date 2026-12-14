struct Vertex {
    @builtin(position) pos: vec4f,
    @location(0) local: vec2f,
    @location(1) colour_kind: vec4f,
}

@vertex fn vertex(@builtin(vertex_index) i: u32,
                  @location(0) rect: vec4f, @location(1) colour_kind: vec4f) -> Vertex {
    let corner = vec2f(f32(i & 1u), f32(i >> 1u)) * 2.0 - 1.0;
    return Vertex(vec4f(rect.xy + corner * rect.zw, 0.0, 1.0), corner, colour_kind);
}

fn coverage(v: Vertex) -> f32 {
    let d = length(v.local);
    let a = clamp(0.5 + (1.0 - d) / max(fwidth(d), 0.00001), 0.0, 1.0);
    return select(1.0, a, v.colour_kind.w > 0.5);
}

@fragment fn srgb_target(v: Vertex) -> @location(0) vec4f {
    let c = v.colour_kind.rgb;
    let linear = select(c / 12.92, pow((c + 0.055) / 1.055, vec3f(2.4)), c > vec3f(0.04045));
    return vec4f(linear, coverage(v));
}

@fragment fn plain_target(v: Vertex) -> @location(0) vec4f {
    return vec4f(v.colour_kind.rgb, coverage(v));
}
