struct World {
    view:mat4x4f,light:mat4x4f,eye:vec4f,sun:vec4f,sky:vec4f,ground:vec4f,
    // sRGB target, metres per shadow texel, ambient strength, reserved
    settings:vec4f,
}
@group(0) @binding(0) var<uniform> world:World;
@group(1) @binding(0) var map:texture_depth_2d;
@group(1) @binding(1) var cmp:sampler_comparison;

struct Input {
    @location(0) point:vec3f, @location(1) normal:vec3f,
    @location(2) centre:vec3f, @location(3) rotation:vec4f,
    @location(4) size:vec3f, @location(5) colour:vec4f,
}
struct Output {
    @builtin(position) clip:vec4f, @location(0) point:vec3f,
    @location(1) normal:vec3f, @location(2) colour:vec3f,
}
fn rotate(q:vec4f,v:vec3f)->vec3f {
    return v+2.*cross(q.xyz,cross(q.xyz,v)+q.w*v);
}
fn point(i:Input)->vec3f {
    var p=i.point*i.size;
    if i.colour.w>0.5 {
        p.y=0.5*(i.normal.y*i.size.x+sign(i.point.y)*(i.size.y-i.size.x));
    }
    return rotate(i.rotation,p)+i.centre;
}
@vertex fn shadow(i:Input)->@builtin(position) vec4f{
    return world.light*vec4f(point(i),1.);
}
@vertex fn vertex(i:Input)->Output {
    let p=point(i);
    let n=rotate(i.rotation,select(normalize(i.normal/i.size),i.normal,i.colour.w>0.5));
    let c=i.colour.rgb;
    let linear=select(c/12.92,pow((c+0.055)/1.055,vec3f(2.4)),c>vec3f(0.04045));
    return Output(world.view*vec4f(p,1.),p,n,linear);
}
fn visibility(p:vec3f,n:vec3f)->f32{
    if world.ground.w==0. {return 1.;}
    let texel=1./f32(textureDimensions(map).x);
    let coord=(world.light*vec4f(p+n*world.settings.y*1.1,1.)).xyz;
    let uv=coord.xy*vec2f(0.5,-0.5)+0.5;
    let edge=max(abs(coord.x),abs(coord.y));
    if edge>=1. || coord.z<0. || coord.z>1. {return 1.;}
    var result=0.;
    for(var x=-1;x<=1;x++){
        for(var y=-1;y<=1;y++){
            result+=textureSampleCompareLevel(map,cmp,uv+vec2f(f32(x),f32(y))*texel,coord.z-0.00003);
        }
    }
    return mix(result/9.,1.,smoothstep(0.84,1.,edge));
}
fn encode(c:vec3f)->vec4f{
    if world.settings.x>0. {return vec4f(c,1.);}
    return vec4f(select(c*12.92,1.055*pow(c,vec3f(1./2.4))-0.055,c>vec3f(0.0031308)),1.);
}
fn horizon()->vec3f {return mix(world.sky.rgb,vec3f(1.,0.94,0.85),0.67);}
@fragment fn fragment(i:Output)->@location(0) vec4f{
    let n=normalize(i.normal);
    let diffuse=max(dot(world.sun.xyz,n),0.);
    let lit=visibility(i.point,n);
    let ambient=mix(world.ground.rgb*0.34,vec3f(0.46,0.56,0.69),n.y*0.5+0.5);
    let sun=world.sun.w*vec3f(1.,0.91,0.79)*diffuse*lit;
    let v=world.eye.xyz-i.point;
    let rim=pow(1.-clamp(dot(normalize(v),n),0.,1.),4.);
    let c=i.colour*(ambient*world.settings.z+sun)+rim*vec3f(0.045,0.055,0.065);
    let d=max(length(v)-9.,0.)*world.sky.w;
    return encode(mix(c,horizon(),1.-exp(-d*d)));
}
@vertex fn sky_vertex(@builtin(vertex_index) i:u32)->@builtin(position) vec4f{
    return vec4f(vec2f(f32((i<<1u)&2u),f32(i&2u))*2.-1.,1.,1.);
}
@fragment fn sky_fragment(@builtin(position) p:vec4f)->@location(0) vec4f{
    return encode(mix(world.sky.rgb,horizon(),smoothstep(0.,0.85,p.y/world.eye.w)));
}
