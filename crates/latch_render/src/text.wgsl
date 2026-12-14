@group(0) @binding(0) var masks: texture_2d_array<f32>;
struct Varying {
    @builtin(position) position: vec4f,
    @location(0) pixel: vec2f,
    @location(1) size: vec2f,
    @location(2) @interpolate(flat) layer: u32,
}
@vertex fn vertex(@builtin(vertex_index) i:u32, @builtin(instance_index) layer:u32,
                  @location(0) rect:vec4f, @location(1) size:vec2f)->Varying {
    let uv = vec2f(f32(i & 1u), f32(i >> 1u));
    return Varying(vec4f(rect.xy+uv*rect.zw,0.,1.),uv*size,size,layer);
}
@fragment fn fragment(in:Varying)->@location(0) vec4f {
    let r = in.size.y * 0.30;
    let d = abs(in.pixel-in.size*0.5)-in.size*0.5+vec2f(r);
    let edge = 1.-smoothstep(r-1.,r,length(max(d,vec2f(0.))));
    let mask = textureLoad(masks,vec2i(in.pixel),i32(in.layer),0).r;
    let bg = mix(vec3f(0.009,0.028,0.064),vec3f(0.04,0.13,0.20),1.-in.pixel.y/in.size.y);
    return vec4f(mix(bg,vec3f(1.,0.96,0.80),mask),edge*(0.94+mask*0.06));
}
