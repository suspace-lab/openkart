// Isolated Shadow Pass + 4-Mip Dual-Kawase HDR Bloom Post-Process Shaders for Drift Next-Gen Views.

// ---------------------------------------------------------------------------
// Part 1: Real-Time Sun Shadow Caster Pass (Static 48B & Skinned 48B+40B)
// ---------------------------------------------------------------------------
struct Camera { projection:mat4x4<f32> }
struct Object { modelView:mat4x4<f32>, clientWorld:mat4x4<f32>, clientInverse:mat4x4<f32> }
struct Material { color:vec4<f32>, uv:vec4<f32>, stage:vec4<f32>, alpha:vec4<f32>, factors:vec4<f32>, fogColor:vec4<f32>, fog:vec4<f32>, reserved:vec4<f32>, extra:array<vec4<f32>,8> }
struct ShadowGlobals { eyeToSunClip:mat4x4<f32> }

@group(0) @binding(0) var shadowTex:texture_2d<f32>;
@group(0) @binding(1) var shadowTexSampler:sampler;
@group(1) @binding(0) var<uniform> cameraData:Camera;
@group(1) @binding(1) var<uniform> objectData:Object;
@group(1) @binding(2) var<uniform> m:Material;
@group(2) @binding(0) var<uniform> bones:array<mat4x4<f32>,24>;
@group(3) @binding(0) var<uniform> shadowGlobals:ShadowGlobals;

struct Vertex { @location(0) position:vec3<f32>, @location(1) uv:vec2<f32>, @location(2) color:vec4<f32>, @location(3) normal:vec3<f32> }
struct SkinVertex { @location(4) position:vec3<f32>, @location(5) normal:vec3<f32>, @location(6) influence:vec4<f32> }
struct ShadowOut { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32> }

fn shadeShadowVertex(v:Vertex)->ShadowOut {
  let mv = objectData.modelView * vec4<f32>(v.position, 1.0);
  let sunClip = shadowGlobals.eyeToSunClip * mv;
  var out:ShadowOut;
  // Keep homogeneous clipping and render-target coordinates.
  out.position = vec4<f32>(sunClip.xy, (sunClip.z + sunClip.w) * 0.5, sunClip.w);
  out.uv = v.uv;
  if m.factors.y != 0.0 {
    let c = cos(m.stage.x); let s = sin(m.stage.x);
    let x = v.uv.x - 0.5 - m.uv.x; let y = v.uv.y - 0.5 - m.uv.y;
    out.uv = vec2<f32>(0.5 + c * m.uv.z * x - s * m.uv.w * y, 0.5 - s * m.uv.z * x - c * m.uv.w * y);
  }
  return out;
}

@vertex fn shadow_vertex(v:Vertex)->ShadowOut { return shadeShadowVertex(v); }
@vertex fn shadow_vertex_gpu(v:Vertex, s:SkinVertex)->ShadowOut {
  var p = s.position;
  let a = u32(s.influence.x); let b = u32(s.influence.y);
  if a < 24u { p = (bones[a] * vec4<f32>(s.position, 1.0)).xyz; }
  if b != 65535u {
    var p1 = s.position;
    if b < 24u { p1 = (bones[b] * vec4<f32>(s.position, 1.0)).xyz; }
    p = p * s.influence.z + p1 * s.influence.w;
  }
  var vOut = v; vOut.position = p;
  return shadeShadowVertex(vOut);
}

@fragment fn shadow_fragment_opaque() {}
@fragment fn shadow_fragment_masked(in:ShadowOut) {
  let alpha = textureSample(shadowTex, shadowTexSampler, in.uv).a;
  let compare = m.alpha.y;
  let cutoff = m.alpha.z;
  if compare == 1.0 ||
     (compare == 2.0 && alpha >= cutoff) ||
     (compare == 3.0 && alpha != cutoff) ||
     (compare == 4.0 && alpha > cutoff) ||
     (compare == 5.0 && alpha <= cutoff) ||
     (compare == 6.0 && alpha == cutoff) ||
     (compare == 7.0 && alpha < cutoff) {
    discard;
  }
}

// ---------------------------------------------------------------------------
// Part 2: Fullscreen Quad + 4-Mip Dual-Kawase HDR Bloom Post-Process
// ---------------------------------------------------------------------------
struct BloomParams { texelAndThreshold:vec4<f32> }
@group(0) @binding(0) var bloomSrc:texture_2d<f32>;
@group(0) @binding(1) var bloomSampler:sampler;
@group(0) @binding(2) var<uniform> bloomParams:BloomParams;
@group(0) @binding(3) var hdrScene:texture_2d<f32>;

struct QuadOut { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32> }

@vertex fn bloom_quad_vs(@builtin(vertex_index) idx:u32)->QuadOut {
  var pos = array<vec2<f32>, 3>(
    vec2<f32>(-1.0, -1.0),
    vec2<f32>( 3.0, -1.0),
    vec2<f32>(-1.0,  3.0)
  );
  let p = pos[idx];
  var o:QuadOut;
  o.position = vec4<f32>(p, 0.0, 1.0);
  o.uv = vec2<f32>(p.x * 0.5 + 0.5, 0.5 - p.y * 0.5);
  return o;
}

fn extractHdrHighlight(hdr:vec3<f32>, threshold:f32, knee:f32)->vec3<f32> {
  let luminance = dot(hdr, vec3<f32>(0.2126, 0.7152, 0.0722));
  let soft = clamp(luminance - threshold + 0.5 * knee, 0.0, knee);
  let retained = max(luminance - threshold, soft * soft / max(2.0 * knee, 1e-5));
  return hdr * (retained / max(luminance, 1e-4));
}

@fragment fn bloom_threshold_downsample_fs(in:QuadOut)->@location(0) vec4<f32> {
  let t = bloomParams.texelAndThreshold.xy;
  let thresh = bloomParams.texelAndThreshold.z;
  let knee = bloomParams.texelAndThreshold.w;
  let c0 = extractHdrHighlight(textureSample(bloomSrc, bloomSampler, in.uv).rgb, thresh, knee) * 0.5;
  let c1 = extractHdrHighlight(textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x, -t.y)).rgb, thresh, knee) * 0.125;
  let c2 = extractHdrHighlight(textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x, -t.y)).rgb, thresh, knee) * 0.125;
  let c3 = extractHdrHighlight(textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x,  t.y)).rgb, thresh, knee) * 0.125;
  let c4 = extractHdrHighlight(textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x,  t.y)).rgb, thresh, knee) * 0.125;
  return vec4<f32>(c0 + c1 + c2 + c3 + c4, 1.0);
}

@fragment fn bloom_downsample_fs(in:QuadOut)->@location(0) vec4<f32> {
  let t = bloomParams.texelAndThreshold.xy;
  let c0 = textureSample(bloomSrc, bloomSampler, in.uv).rgb * 0.5;
  let c1 = textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x, -t.y)).rgb * 0.125;
  let c2 = textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x, -t.y)).rgb * 0.125;
  let c3 = textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x,  t.y)).rgb * 0.125;
  let c4 = textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x,  t.y)).rgb * 0.125;
  return vec4<f32>(c0 + c1 + c2 + c3 + c4, 1.0);
}

@fragment fn bloom_upsample_fs(in:QuadOut)->@location(0) vec4<f32> {
  let t = bloomParams.texelAndThreshold.xy;
  var sum = textureSample(bloomSrc, bloomSampler, in.uv).rgb * 4.0;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x,  0.0)).rgb * 2.0;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x,  0.0)).rgb * 2.0;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( 0.0, -t.y)).rgb * 2.0;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( 0.0,  t.y)).rgb * 2.0;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x, -t.y)).rgb;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x, -t.y)).rgb;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>(-t.x,  t.y)).rgb;
  sum += textureSample(bloomSrc, bloomSampler, in.uv + vec2<f32>( t.x,  t.y)).rgb;
  return vec4<f32>(sum * (1.0 / 16.0) * bloomParams.texelAndThreshold.w, 1.0);
}

// D65 linear sRGB <-> D60 ACEScg with chromatic adaptation. WGSL stores columns.
const SRGB_TO_AP1 = mat3x3<f32>(
  vec3<f32>(0.6130974, 0.0701942, 0.0206156),
  vec3<f32>(0.3395231, 0.9163539, 0.1095698),
  vec3<f32>(0.0473795, 0.0134519, 0.8698146));
const AP1_TO_SRGB = mat3x3<f32>(
  vec3<f32>(1.7050510, -0.1302564, -0.0240034),
  vec3<f32>(-0.6217921, 1.1408047, -0.1289690),
  vec3<f32>(-0.0832589, -0.0105483, 1.1529724));
const AP1_TO_AP0 = mat3x3<f32>(
  vec3<f32>(0.6954522, 0.0447946, -0.0055259),
  vec3<f32>(0.1406787, 0.8596711, 0.0040252),
  vec3<f32>(0.1638691, 0.0955343, 1.0015007));
const AP0_TO_AP1 = mat3x3<f32>(
  vec3<f32>(1.4514393, -0.0765538, 0.0083161),
  vec3<f32>(-0.2365107, 1.1762297, -0.0060324),
  vec3<f32>(-0.2149286, -0.0996759, 0.9977163));
const FILM_SLOPE = 0.88;
const FILM_TOE = 0.55;
const FILM_SHOULDER = 0.26;
const FILM_WHITE_CLIP = 0.04;

fn rrtSweeteners(input:vec3<f32>)->vec3<f32> {
  let peak = max(input.r, max(input.g, input.b));
  let low = min(input.r, min(input.g, input.b));
  let saturation = (max(peak, 1e-5) - max(low, 1e-5)) / max(peak, 1e-2);
  let chroma = sqrt(max(dot(input, input - input.gbr), 0.0));
  let yc = (input.r + input.g + input.b + 1.75 * chroma) / 3.0;
  let sigmoidIn = (saturation - 0.4) / 0.2;
  let sigmoidBase = max(1.0 - 0.5 * abs(sigmoidIn), 0.0);
  let glowGain = 0.025 * (1.0 + sign(sigmoidIn) * (1.0 - sigmoidBase * sigmoidBase));
  let glow = glowGain * clamp(0.08 / max(yc, 1e-5) - 0.5, 0.0, 1.0);
  var ap0 = input * (1.0 + glow);
  if saturation > 1e-5 {
    let redHue = atan2(sqrt(3.0) * (ap0.g - ap0.b), 2.0 * ap0.r - ap0.g - ap0.b);
    let redWeight = 1.0 - smoothstep(0.0, radians(67.5), abs(redHue));
    ap0.r += redWeight * redWeight * saturation * (0.03 - ap0.r) * 0.18;
  }
  return ap0;
}

// Keep the slope at both joins in log exposure. The shoulder reserves the top 26% of display luminance.
fn filmicToneScale(working:vec3<f32>)->vec3<f32> {
  let toeScale = 1.0 - FILM_TOE;
  let shoulderScale = FILM_SHOULDER + FILM_WHITE_CLIP;
  let middleGray = 0.18;
  let toeRatio = middleGray / toeScale - 1.0;
  let toeMatch = log2(middleGray) / log2(10.0) - 0.5 * log((1.0 + toeRatio) / (1.0 - toeRatio)) * toeScale / FILM_SLOPE;
  let shoulderMatch = toeMatch + (1.0 - FILM_SHOULDER - toeScale) / FILM_SLOPE;
  let logColor = log2(max(working, vec3<f32>(1e-10))) / log2(10.0);
  let straight = toeScale + FILM_SLOPE * (logColor - toeMatch);
  let toeColor = 2.0 * toeScale / (1.0 + exp(-2.0 * FILM_SLOPE / toeScale * (logColor - toeMatch)));
  let shoulderColor = 1.0 + FILM_WHITE_CLIP - 2.0 * shoulderScale / (1.0 + exp(2.0 * FILM_SLOPE / shoulderScale * (logColor - shoulderMatch)));
  let low = select(straight, toeColor, logColor < vec3<f32>(toeMatch));
  return select(low, shoulderColor, logColor > vec3<f32>(shoulderMatch));
}

fn filmic(hdr:vec3<f32>, grade:vec2<f32>)->vec3<f32> {
  let ap0 = AP1_TO_AP0 * (SRGB_TO_AP1 * hdr);
  let ap1 = max(AP0_TO_AP1 * rrtSweeteners(ap0), vec3<f32>(0.0));
  let luma = dot(ap1, vec3<f32>(0.2722287, 0.6740818, 0.0536895));
  let saturated = max(mix(vec3<f32>(luma), ap1, grade.y), vec3<f32>(0.0));
  let contrasted = 0.18 * pow(saturated / 0.18, vec3<f32>(grade.x));
  return clamp(AP1_TO_SRGB * filmicToneScale(contrasted), vec3<f32>(0.0), vec3<f32>(1.0));
}

fn linearToSrgb(x:vec3<f32>)->vec3<f32> {
  return select(1.055 * pow(x, vec3<f32>(1.0 / 2.4)) - 0.055, 12.92 * x, x <= vec3<f32>(0.0031308));
}

@fragment fn bloom_composite_fs(in:QuadOut)->@location(0) vec4<f32> {
  let scene = textureSample(hdrScene, bloomSampler, in.uv);
  let bloom = textureSample(bloomSrc, bloomSampler, in.uv).rgb * bloomParams.texelAndThreshold.z;
  // Only the scene sample is premultiplied. Do not amplify blurred bloom at partial coverage edges.
  let coverage = clamp(scene.a, 0.0, 1.0);
  let hdr = (scene.rgb / max(coverage, 1e-4) + bloom) * bloomParams.texelAndThreshold.w;
  let display = linearToSrgb(filmic(hdr, bloomParams.texelAndThreshold.xy));
  return vec4<f32>(display * coverage, coverage);
}

struct ContactParams {
  projection:vec4<f32>,
  viewport:vec4<f32>,
  bounds:vec4<f32>,
  depthAndStrength:vec4<f32>,
}
@group(0) @binding(4) var contactDepth:texture_2d<f32>;
@group(0) @binding(5) var contactSampler:sampler;
@group(0) @binding(6) var<uniform> contact:ContactParams;

fn contactPosition(pixel:vec2<f32>)->vec3<f32> {
  if any(pixel < contact.bounds.xy) || any(pixel >= contact.bounds.zw) {
    return vec3<f32>(0.0, 0.0, 10000.0);
  }
  let size = vec2<f32>(textureDimensions(contactDepth));
  let samplePixel = floor(pixel) + 0.5;
  let raw = textureSampleLevel(contactDepth, contactSampler, samplePixel / size, 0.0).r;
  let depth = (raw - contact.depthAndStrength.x) * contact.depthAndStrength.y;
  if depth >= 0.99998 {
    return vec3<f32>(0.0, 0.0, 10000.0);
  }
  let ndc = (samplePixel - contact.viewport.xy) / contact.viewport.zw * 2.0 - 1.0;
  let z = contact.projection.w / min(depth * 2.0 - 1.0 + contact.projection.z, -1e-6);
  return vec3<f32>(ndc * z / contact.projection.xy, z);
}

fn contactTangent(pixel:vec2<f32>, center:vec3<f32>, offset:vec2<f32>)->vec3<f32> {
  let left = center - contactPosition(pixel - offset);
  let right = contactPosition(pixel + offset) - center;
  return select(left, right, abs(right.z) < abs(left.z));
}

@fragment fn contact_occlusion_fs(in:QuadOut)->@location(0) vec4<f32> {
  let pixel = in.position.xy;
  let center = contactPosition(pixel);
  if center.z <= 0.0 || center.z >= 120.0 {
    return vec4<f32>(0.0);
  }
  let dx = contactTangent(pixel, center, vec2<f32>(1.0, 0.0));
  let dy = contactTangent(pixel, center, vec2<f32>(0.0, 1.0));
  let crossNormal = cross(dx, dy);
  let normal = crossNormal * select(1.0, -1.0, crossNormal.z > 0.0) / max(length(crossNormal), 1e-6);
  let radius = contact.depthAndStrength.w;
  let pixelRadius = clamp(radius / center.z * contact.viewport.zw * contact.projection.xy * 0.5,
    vec2<f32>(2.0), vec2<f32>(36.0));
  let offsets = array<vec2<f32>, 8>(
    vec2<f32>(0.40, 0.0), vec2<f32>(-0.40, 0.0), vec2<f32>(0.0, 0.40), vec2<f32>(0.0, -0.40),
    vec2<f32>(0.55, 0.55), vec2<f32>(-0.55, -0.55), vec2<f32>(-0.55, 0.55), vec2<f32>(0.55, -0.55));
  var occlusion = 0.0;
  for (var i = 0u; i < 8u; i += 1u) {
    let delta = contactPosition(pixel + offsets[i] * pixelRadius) - center;
    let distance = length(delta);
    let angle = dot(normal, delta) / max(distance, 1e-5);
    let weight = 1.0 - smoothstep(0.15 * radius, radius, distance);
    occlusion += smoothstep(0.12, 0.75, angle) * weight;
  }
  let fade = 1.0 - smoothstep(75.0, 120.0, center.z);
  return vec4<f32>(0.0, 0.0, 0.0, min(occlusion * 0.32, 1.0) * contact.depthAndStrength.z * fade);
}
