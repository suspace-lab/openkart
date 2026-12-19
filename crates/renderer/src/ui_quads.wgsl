struct View { size:vec2<f32>, premultiplied:f32, dashboard:f32 }
@group(0) @binding(0) var<uniform> view:View;
@group(1) @binding(0) var image:texture_2d<f32>;
@group(1) @binding(1) var imageSampler:sampler;
struct Vertex { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) color:vec4<f32>, @location(2) clip:vec4<f32> }
@vertex fn vertex(@location(0) position:vec2<f32>,@location(1) uv:vec2<f32>,@location(2) color:vec4<f32>,@location(3) clip:vec4<f32>)->Vertex {
 let depth=select(0.5,48.98989486694336/49.5,view.dashboard!=0.0);
 var v:Vertex;v.position=vec4<f32>(2.0*position/view.size-vec2<f32>(1.0),depth,1.0);v.uv=uv;v.color=color;v.clip=clip;return v;
}
@fragment fn fragment(v:Vertex)->@location(0) vec4<f32> {
 let pixel=vec2<f32>(v.position.x,view.size.y-v.position.y);
 if pixel.x<v.clip.x||pixel.y<v.clip.y||pixel.x>=v.clip.z||pixel.y>=v.clip.w { discard; }
 var texel=textureSampleLevel(image,imageSampler,v.uv,0.0);
 if view.dashboard!=0.0 && texel.a*v.color.a<=8.0/255.0 { discard; }
 if view.premultiplied==0.0 { texel=vec4<f32>(texel.rgb*texel.a,texel.a); }
 return vec4<f32>(texel.rgb*v.color.rgb*v.color.a,texel.a*v.color.a);
}
