#version 450

layout(std140,set=0,binding=0) uniform M4Uniforms {
vec4 clearValue;
vec4 m4ViewportTransform;
};
layout(location=0) in vec3 position;
void m4_original_main(){gl_Position=vec4(position.xy,1.,1.);}
void main(){m4_original_main();gl_Position.xy=gl_Position.xy*m4ViewportTransform.xy+gl_Position.w*m4ViewportTransform.zw;gl_Position.y=-gl_Position.y;gl_Position.z=(gl_Position.z+gl_Position.w)*0.5;}
