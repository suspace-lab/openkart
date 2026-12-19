struct Params {color:vec4<f32>,offset:vec2<f32>,mode:u32,pad:u32}
@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var imageSampler:sampler;
@group(0) @binding(2) var mask:texture_2d<f32>;
@group(0) @binding(3) var<uniform> p:Params;
struct Fragment {@builtin(position) position:vec4<f32>,@location(0) uv:vec2<f32>}
// Port targets retain GL-compatible bottom-up contents: shader-interface and
// vertex_target invert clip Y, while PRESENT flips the target for display.
// Thus this triangle's physical top-origin UV is the original GL framebuffer
// UV. Keep GL offsets unchanged and invert only the decoded PNG mask lookup.
@vertex fn vertex(@builtin(vertex_index) id:u32)->Fragment{var positions=array<vec2<f32>,3>(vec2<f32>(-1.,-1.),vec2<f32>(3.,-1.),vec2<f32>(-1.,3.));var o:Fragment;let xy=positions[id];o.position=vec4<f32>(xy,0.,1.);o.uv=vec2<f32>((xy.x+1.)*.5,(1.-xy.y)*.5)+p.offset;return o;}
@fragment fn fragment(v:Fragment)->@location(0) vec4<f32>{let color=textureSample(image,imageSampler,v.uv);if p.mode==0u{return color;}if p.mode==1u{return vec4<f32>(color.rgb*p.color.rgb,p.color.a);}return vec4<f32>(color.rgb,textureSample(mask,imageSampler,vec2<f32>(v.uv.x,1.-v.uv.y)).a*p.color.a);}
