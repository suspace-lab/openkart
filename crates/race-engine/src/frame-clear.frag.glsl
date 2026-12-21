#version 450

layout(std140,set=0,binding=0) uniform M4Uniforms {
vec4 clearValue;
vec4 m4ViewportTransform;
};
layout(location=0) out vec4 m4_color;
void main(){m4_color=clearValue;}