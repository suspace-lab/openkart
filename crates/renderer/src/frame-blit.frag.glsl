#version 450

layout(std140,set=0,binding=0) uniform M4Uniforms {
float flipY;
vec4 m4ViewportTransform;
};
layout(set=1,binding=0) uniform texture2D m4_image_map;
layout(set=1,binding=1) uniform sampler m4_sampler_map;
#define map sampler2D(m4_image_map,m4_sampler_map)
layout(location=0) out vec4 m4_color;
layout(location=0) in vec2 vUv;void main(){m4_color=texture(map,vec2(vUv.x,mix(vUv.y,1.-vUv.y,flipY)));}