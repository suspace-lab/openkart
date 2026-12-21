struct Vertex {
    @location(0) clip: vec4<f32>,
    @location(1) uv: vec2<f32>,
    @location(2) color: vec4<f32>,
};
struct Output {
    @builtin(position) clip: vec4<f32>,
    @location(0) uv: vec2<f32>,
    @location(1) color: vec4<f32>,
};
@group(0) @binding(0) var image: texture_2d<f32>;
@group(0) @binding(1) var image_sampler: sampler;
@group(1) @binding(0) var<uniform> transform: mat4x4<f32>;
@vertex fn vertex(v: Vertex) -> Output {
    var o: Output; o.clip = transform * v.clip; o.uv = v.uv; o.color = v.color; return o;
}
@fragment fn fragment(v: Output) -> @location(0) vec4<f32> {
    return textureSample(image, image_sampler, v.uv) * v.color;
}
