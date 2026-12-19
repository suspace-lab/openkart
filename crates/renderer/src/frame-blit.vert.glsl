#version 450

layout(std140,set=0,binding=0) uniform M4Uniforms {
float flipY;
vec4 m4ViewportTransform;
};
layout(set=1,binding=0) uniform texture2D m4_image_map;
layout(set=1,binding=1) uniform sampler m4_sampler_map;
#define map sampler2D(m4_image_map,m4_sampler_map)
layout(location=1) in vec3 position;
layout(location=0) in vec2 uv;layout(location=0) out vec2 vUv;void m4_original_main(){vUv=uv;gl_Position=vec4(position,1.);}
void main(){m4_original_main();gl_Position.xy=gl_Position.xy*m4ViewportTransform.xy+gl_Position.w*m4ViewportTransform.zw;gl_Position.y=-gl_Position.y;gl_Position.z=(gl_Position.z+gl_Position.w)*0.5;}
