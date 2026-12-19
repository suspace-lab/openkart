// Isolated UE4 Next-Gen World Shader (active ONLY when SceneInstance::drift_pbr is configured).
// Classic views continue compiling the untouched world_scene.wgsl.
override MATERIAL_KIND:f32=-1.0;
override ALPHA_TEST:f32=-1.0;
override FOG_MODE:f32=-1.0;

struct Camera { projection:mat4x4<f32> }
struct Object { modelView:mat4x4<f32>, clientWorld:mat4x4<f32>, clientInverse:mat4x4<f32> }
struct Material { color:vec4<f32>, uv:vec4<f32>, stage:vec4<f32>, alpha:vec4<f32>, factors:vec4<f32>, fogColor:vec4<f32>, fog:vec4<f32>, reserved:vec4<f32>, extra:array<vec4<f32>,8> }
struct DriftGlobals {
  eyeToSunClip: mat4x4<f32>,
  eyeToWorld: mat4x4<f32>,
  sunDirAndTime: vec4<f32>,
  sunColorAndShadowRadius: vec4<f32>,
  fogColorAndDensity: vec4<f32>,
  fogHeightAndInscatter: vec4<f32>,
  cameraPosAndExposure: vec4<f32>,
  waterAndWind: vec4<f32>,
  atmosphereAndStorage: vec4<f32>,
  skyDiffuseSh: array<vec4<f32>, 7>,
}

@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var imageSampler:sampler;
@group(0) @binding(2) var toonImage:texture_2d<f32>;
@group(0) @binding(3) var toonSampler:sampler;
@group(0) @binding(4) var normalOrmImage:texture_2d<f32>;
@group(0) @binding(5) var normalOrmSampler:sampler;
@group(0) @binding(6) var l1OrDetailImage:texture_2d<f32>;
@group(0) @binding(7) var l1OrDetailSampler:sampler;
@group(0) @binding(8) var iblImage:texture_2d<f32>;
@group(0) @binding(9) var iblSampler:sampler;
@group(0) @binding(10) var localShadowMap:texture_depth_2d;
@group(0) @binding(11) var localShadowSampler:sampler_comparison;
@group(0) @binding(12) var<uniform> driftGlobals:DriftGlobals;
@group(0) @binding(13) var emissiveImage:texture_2d<f32>;
@group(0) @binding(14) var emissiveSampler:sampler;

@group(1) @binding(0) var<uniform> cameraData:Camera;
@group(1) @binding(1) var<uniform> objectData:Object;
@group(1) @binding(2) var<uniform> m:Material;
@group(2) @binding(0) var<uniform> bones:array<mat4x4<f32>,24>;
@group(3) @binding(0) var<uniform> viewportTransform:vec4<f32>;

fn scopeViewport(position:vec4<f32>)->vec4<f32>{
  if all(viewportTransform==vec4<f32>(1.0,1.0,0.0,0.0)){return position;}
  return vec4<f32>(position.xy*viewportTransform.xy+position.ww*viewportTransform.zw,position.zw);
}
fn materialKind()->f32 {if MATERIAL_KIND>=0.0{return MATERIAL_KIND;}return m.reserved.x;}
fn alphaEnabled()->bool {if ALPHA_TEST>=0.0{return ALPHA_TEST!=0.0;}return m.alpha.x!=0.0;}
fn fogMode()->f32 {if FOG_MODE>=0.0{return FOG_MODE;}return m.fogColor.w;}

struct Vertex { @location(0) position:vec3<f32>, @location(1) uv:vec2<f32>, @location(2) color:vec4<f32>, @location(3) normal:vec3<f32> }
struct SkinVertex { @location(4) position:vec3<f32>, @location(5) normal:vec3<f32>, @location(6) influence:vec4<f32> }
struct Fragment {
  @builtin(position) position:vec4<f32>,
  @location(0) uv:vec2<f32>,
  @location(1) color:vec4<f32>,
  @location(2) fog:vec2<f32>,
  @location(3) toonUV:vec2<f32>,
  @location(4) viewVec:vec3<f32>,
  @location(5) sunShadowCoord:vec4<f32>,
  @location(6) actorNormal:vec3<f32>,
}

fn shadeVertex(v:Vertex)->Fragment {
  var o:Fragment;
  var localPos = v.position;
  let kind = materialKind();
  let timeSec = driftGlobals.sunDirAndTime.w;

  // UE4 SimpleGrassWind canopy sway on foliage (factors.z == 2.0), synchronized to race clock
  if (kind == 8.0 || kind == 9.0) && m.factors.z > 1.5 && m.factors.z < 2.5 {
    let wpBase = (objectData.clientWorld * vec4<f32>(localPos, 1.0)).xyz;
    let windStrength = driftGlobals.waterAndWind.w;
    let canopyMask = clamp(v.normal.y * 0.5 + 0.5, 0.15, 1.0);
    let phaseA = timeSec * 2.15 + wpBase.x * 0.37 + wpBase.z * 0.29 + wpBase.y * 0.19;
    let phaseB = timeSec * 3.40 - wpBase.x * 0.23 + wpBase.z * 0.43;
    localPos.x += (sin(phaseA) * 0.085 + cos(phaseB) * 0.035) * canopyMask * windStrength;
    localPos.z += (cos(phaseA * 0.91) * 0.075 + sin(phaseB) * 0.030) * canopyMask * windStrength;
    localPos.y += sin(phaseB * 1.15) * 0.022 * canopyMask * windStrength;
  }

  let mv = objectData.modelView * vec4<f32>(localPos, 1.0);
  let clip = cameraData.projection * mv;
  o.position = vec4<f32>(clip.xy, (clip.z + clip.w) * 0.5, clip.w);
  o.uv = v.uv;
  o.viewVec = vec3<f32>(0.0);
  o.sunShadowCoord = vec4<f32>(0.0);
  o.actorNormal = vec3<f32>(0.0, 1.0, 0.0);

  if kind == 8.0 || kind == 9.0 {
    o.sunShadowCoord = driftGlobals.eyeToSunClip * mv;
    let wp = (objectData.clientWorld * vec4<f32>(localPos, 1.0)).xyz;
    let wnRaw = (objectData.clientWorld * vec4<f32>(v.normal, 0.0)).xyz;
    let wnLen = length(wnRaw);
    var wn = vec3<f32>(0.0, 1.0, 0.0);
    if wnLen > 1e-6 { wn = wnRaw / wnLen; }
    let worldMapped = m.uv.z > 0.0 && m.factors.z != 4.0;
    if worldMapped {
      o.uv = wp.xz / m.uv.z;
    } else {
      o.uv = v.uv * m.uv.xy + vec2<f32>(m.stage.y - 1.0, 0.0) * timeSec;
    }
    // Note: stage.y is always 1.0 for normal Drift materials; UV panner uses m.reserved.z (values[29])
    if !worldMapped {
      o.uv = v.uv * m.uv.xy;
      if abs(m.reserved.z) > 1e-4 {
        o.uv.y -= m.reserved.z * timeSec;
      }
    }
    o.color = vec4<f32>(v.color.xyz, wn.x);
    o.actorNormal.x = v.color.w;
    o.toonUV = wn.yz;
    o.viewVec = driftGlobals.cameraPosAndExposure.xyz - wp;
    o.fog = vec2<f32>(-mv.z, length(mv.xyz));
    return o;
  }

  // Classic materials (0..7) inside the Drift race world:
  let wpActor = (driftGlobals.eyeToWorld * mv).xyz;
  o.viewVec = driftGlobals.cameraPosAndExposure.xyz - wpActor;
  if kind == 1.0 || kind == 7.0 {
    o.actorNormal = (driftGlobals.eyeToWorld * objectData.modelView * vec4<f32>(v.normal, 0.0)).xyz;
  }
  if m.factors.y != 0.0 {
    let c = cos(m.stage.x); let s = sin(m.stage.x);
    let x = v.uv.x - 0.5 - m.uv.x; let y = v.uv.y - 0.5 - m.uv.y;
    o.uv = vec2<f32>(0.5 + c * m.uv.z * x - s * m.uv.w * y, 0.5 - s * m.uv.z * x - c * m.uv.w * y);
  }
  o.toonUV = vec2<f32>(0.0);
  if kind == 1.0 || (kind == 7.0 && m.extra[2].w != 0.0) {
    let direction = -vec3<f32>(objectData.clientWorld[0].z, objectData.clientWorld[1].z, objectData.clientWorld[2].z) / max(length(objectData.clientWorld[0].xyz), 1e-6);
    o.toonUV = vec2<f32>(m.reserved.w * (dot(v.normal, direction) + m.reserved.y), m.reserved.z);
  }
  if kind == 7.0 && m.extra[2].w == 0.0 {
    let eyeObject = (objectData.clientInverse * vec4<f32>(m.extra[2].xyz, 1.0)).xyz;
    let incidentDelta = m.extra[1].xyz - eyeObject;
    let incidentLength = length(incidentDelta);
    var incidentObject = vec3<f32>(1.0);
    if incidentLength != 0.0 { incidentObject = incidentDelta / incidentLength; }
    let reflectedObject = incidentObject - 2.0 * dot(v.normal, incidentObject) * v.normal;
    let reflectedClient = (objectData.clientWorld * vec4<f32>(reflectedObject, 0.0)).xyz;
    o.toonUV = 0.5 * (reflectedClient.xy + vec2<f32>(1.0)) + m.extra[3].xy;
  }
  if kind == 2.0 {
    let w = 1.0 / v.uv.x;
    let ndc = vec3<f32>(2.0 * v.position.x / m.extra[0].x - 1.0, 1.0 - 2.0 * v.position.y / m.extra[0].y, 2.0 * v.position.z - 1.0);
    o.position = vec4<f32>(ndc.xy * w, ((ndc.z + 1.0) * 0.5) * w, w);
  }
  if kind == 3.0 || kind == 4.0 {
    o.position = vec4<f32>(v.position.xy, (v.position.z + 1.0) * 0.5, 1.0);
  }
  if kind == 5.0 {
    var position = objectData.modelView[3];
    let scale = vec2<f32>(length(objectData.clientWorld[0].xyz), length(objectData.clientWorld[1].xyz));
    let xy = v.position.xy * scale;
    let c = cos(m.reserved.y); let s = sin(m.reserved.y);
    position.x += c * xy.x - s * xy.y;
    position.y += s * xy.x + c * xy.y;
    let bClip = cameraData.projection * position;
    o.position = vec4<f32>(bClip.xy, (bClip.z + bClip.w) * 0.5, bClip.w);
    o.fog = vec2<f32>(-position.z, length(position.xyz));
    o.color = v.color;
    return o;
  }
  o.color = v.color;
  o.fog = vec2<f32>(-mv.z, length(mv.xyz));
  return o;
}

fn alphaPass(value:f32)->bool {
  let a=m.alpha.y;let r=m.alpha.z;
  if a==1.0{return false;}if a==2.0{return value<r;}if a==3.0{return value==r;}
  if a==4.0{return value<=r;}if a==5.0{return value>r;}if a==6.0{return value!=r;}if a==7.0{return value>=r;}
  return true;
}

fn octEncode(dir:vec3<f32>)->vec2<f32> {
  let invL1 = 1.0 / max(abs(dir.x) + abs(dir.y) + abs(dir.z), 1e-5);
  var p = dir.xz * invL1;
  if dir.y < 0.0 {
    let sx = select(-1.0, 1.0, p.x >= 0.0);
    let sy = select(-1.0, 1.0, p.y >= 0.0);
    p = (vec2<f32>(1.0) - abs(p.yx)) * vec2<f32>(sx, sy);
  }
  return clamp(p * 0.5 + vec2<f32>(0.5), vec2<f32>(0.002), vec2<f32>(0.998));
}

fn sampleOctahedralIbl(dir:vec3<f32>, roughness:f32)->vec3<f32> {
  let uv = octEncode(dir);
  let lod = clamp(roughness, 0.0, 1.0) * 5.0;
  let rgbe = textureSampleLevel(iblImage, iblSampler, uv, lod);
  // RGBM decoding (multiplier 6.0 in linear HDR)
  let hdr = rgbe.rgb * (rgbe.a * 6.0);
  return hdr * hdr;
}

fn sampleLocalSunShadow(shadowCoord:vec4<f32>)->f32 {
  let shadowRadius = driftGlobals.sunColorAndShadowRadius.w;
  if shadowRadius <= 0.5 { return 1.0; }
  let proj = shadowCoord.xyz / max(shadowCoord.w, 1e-5);
  // The caster writes an offscreen wgpu texture, with Y=0 at the top.
  let uv = vec2<f32>(proj.x * 0.5 + 0.5, -proj.y * 0.5 + 0.5);
  let z = proj.z * 0.5 + 0.5;
  let edgeFade = clamp((0.98 - max(abs(proj.x), abs(proj.y))) * 8.0, 0.0, 1.0);
  if edgeFade <= 0.001 || z <= 0.0005 || z >= 0.9995 {
    return 1.0;
  }
  // Keep the penumbra stable in world space as the shadow frustum changes.
  let stepUv = min(0.04 / (2.0 * shadowRadius), 0.009);
  let dx = vec2<f32>(stepUv, 0.0);
  let dy = vec2<f32>(0.0, stepUv);
  let d = z - 0.0002;
  let center = textureSampleCompareLevel(localShadowMap, localShadowSampler, uv, d);
  let sides = textureSampleCompareLevel(localShadowMap, localShadowSampler, uv - dx, d)
            + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv + dx, d)
            + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv - dy, d)
            + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv + dy, d);
  let corners = textureSampleCompareLevel(localShadowMap, localShadowSampler, uv - dx - dy, d)
              + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv + dx - dy, d)
              + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv - dx + dy, d)
              + textureSampleCompareLevel(localShadowMap, localShadowSampler, uv + dx + dy, d);
  let pcf = (4.0 * center + 2.0 * sides + corners) / 16.0;
  return mix(1.0, pcf, edgeFade);
}

fn srgbToLinear(rgb:vec3<f32>)->vec3<f32> {
  return select(pow((rgb + 0.055) / 1.055, vec3<f32>(2.4)), rgb / 12.92, rgb <= vec3<f32>(0.04045));
}

fn stationarySkyDiffuse(normal:vec3<f32>)->vec3<f32> {
  // Unmapped surfaces use the unoccluded UE world-space sky lookup.
  if driftGlobals.skyDiffuseSh[6].w == 0.0 {
    return mix(vec3<f32>(0.22, 0.24, 0.28), vec3<f32>(0.48, 0.62, 0.84), clamp(normal.y * 0.5 + 0.5, 0.0, 1.0));
  }
  let n = normal.xzy;
  let linear = vec4<f32>(n, 1.0);
  let quadratic = n.yzzx * n.xyzz;
  let sh = driftGlobals.skyDiffuseSh;
  let irradiance = vec3<f32>(
    dot(sh[0], linear) + dot(sh[3], quadratic),
    dot(sh[1], linear) + dot(sh[4], quadratic),
    dot(sh[2], linear) + dot(sh[5], quadratic));
  return max(irradiance + sh[6].rgb * (n.x * n.x - n.y * n.y), vec3<f32>(0.0));
}

fn applyUe4ExponentialHeightFog(hdrColor:vec3<f32>, viewFromCam:vec3<f32>, sunDir:vec3<f32>)->vec3<f32> {
  let dist = length(viewFromCam);
  let start = driftGlobals.atmosphereAndStorage.x;
  if dist <= start || dist <= 1e-4 { return hdrColor; }
  let rayDir = viewFromCam / dist;
  let camPos = driftGlobals.cameraPosAndExposure.xyz;
  let baseDensity = driftGlobals.fogColorAndDensity.w;
  let heightFalloff = max(driftGlobals.fogHeightAndInscatter.x, 1e-4);
  let baseHeight = driftGlobals.fogHeightAndInscatter.y;
  let inscatterExp = driftGlobals.fogHeightAndInscatter.z;
  let inscatterInt = driftGlobals.fogHeightAndInscatter.w;

  let fogLength = dist - start;
  let startY = camPos.y + rayDir.y * start;
  let camRelH = clamp((startY - baseHeight) * heightFalloff, -8.0, 8.0);
  let densityAtCam = baseDensity * exp(-camRelH);
  let slopeY = rayDir.y * heightFalloff * fogLength;
  var heightIntegral = fogLength;
  if abs(slopeY) > 0.01 {
    heightIntegral = fogLength * (1.0 - exp(clamp(-slopeY, -50.0, 50.0))) / slopeY;
  }
  let opticalDepth = max(densityAtCam * heightIntegral, 0.0);
  let fogFactor = min(1.0 - exp(-opticalDepth), 0.94) * smoothstep(0.0, 30.0, fogLength);

  let sunAngle = dot(rayDir, sunDir);
  let rayleigh = 0.75 * (1.0 + sunAngle * sunAngle);
  let sunAlign = max(sunAngle, 0.0);
  let mieHalo = pow(sunAlign, inscatterExp) * inscatterInt;
  let baseFogLin = srgbToLinear(max(driftGlobals.fogColorAndDensity.rgb, vec3<f32>(0.0)));
  let sunHaloLin = normalize(max(driftGlobals.sunColorAndShadowRadius.rgb, vec3<f32>(1e-4)));
  let fogRadiance = baseFogLin * mix(1.0, rayleigh, 0.28) + sunHaloLin * mieHalo;
  return mix(hdrColor, fogRadiance, fogFactor);
}

fn perturbNormalCotangent(N:vec3<f32>, dPdx:vec3<f32>, dPdy:vec3<f32>, dUdx:vec2<f32>, dUdy:vec2<f32>, tsNormal:vec3<f32>)->vec3<f32> {
  let dp2perp = cross(dPdy, N);
  let dp1perp = cross(N, dPdx);
  let T = dp2perp * dUdx.x + dp1perp * dUdy.x;
  let B = dp2perp * dUdx.y + dp1perp * dUdy.y;
  let maxLenSq = max(dot(T, T), dot(B, B));
  if maxLenSq < 1e-10 {
    return N;
  }
  let invMax = inverseSqrt(maxLenSq);
  return normalize(T * (tsNormal.x * invMax) + B * (tsNormal.y * invMax) + N * tsNormal.z);
}

fn proceduralWaterNormal(wpXz:vec2<f32>, timeSec:f32)->vec3<f32> {
  let wSpeed = driftGlobals.waterAndWind.xy;
  let freq = max(driftGlobals.waterAndWind.z, 0.08);
  let p1 = wpXz * freq + wSpeed * timeSec * 14.0;
  let p2 = wpXz * (freq * 1.73) - vec2<f32>(wSpeed.y, -wSpeed.x) * timeSec * 19.0;
  let nx = sin(p1.x + cos(p1.y * 0.7)) * 0.075 + cos(p2.x * 1.1 - p2.y * 0.6) * 0.045;
  let nz = cos(p1.y + sin(p1.x * 0.8)) * 0.075 + sin(p2.y * 1.2 + p2.x * 0.5) * 0.045;
  return normalize(vec3<f32>(nx, 1.0, nz));
}

fn shadeDriftPbr(v:Fragment, front:bool)->vec4<f32> {
  // All implicit-derivative samples & dpdx/dpdy MUST stay in uniform control flow at entry!
  let wp = driftGlobals.cameraPosAndExposure.xyz - v.viewVec;
  let dPdx = dpdx(wp);
  let dPdy = dpdy(wp);
  let isRoad = m.factors.z == 4.0;
  let isTerrain = m.factors.z == 3.0;
  let normUv = select(v.uv, wp.xz / max(m.uv.z, 0.01), isRoad);
  let dUdx = dpdx(normUv);
  let dUdy = dpdy(normUv);

  let texel = textureSample(image, imageSampler, v.uv);
  let lmSample = textureSample(toonImage, toonSampler, v.color.xy);
  let normOrm = textureSample(normalOrmImage, normalOrmSampler, normUv);
  let emissiveTexel = textureSample(emissiveImage, emissiveSampler, v.uv);
  let detailUv = select(v.color.xy, wp.xz * 0.42, isTerrain);
  let l1OrDetail = textureSample(l1OrDetailImage, l1OrDetailSampler, detailUv);

  if m.factors.x > 0.5 {
    let sky = select(pow(texel.rgb, vec3<f32>(2.2)), texel.rgb * texel.rgb * 16.0, m.factors.x > 1.5);
    return vec4<f32>(sky * driftGlobals.cameraPosAndExposure.w, 1.0);
  }
  if alphaEnabled() && !alphaPass(texel.a) {
    discard;
  }

  let sunRay = driftGlobals.sunDirAndTime.xyz;
  let L = select(vec3<f32>(0.45, 0.82, 0.36), sunRay / max(length(sunRay), 1e-5), length(sunRay) > 1e-5);
  let camExposure = driftGlobals.cameraPosAndExposure.w;
  if m.factors.z == 5.0 {
    // The foam atlas encodes straight color and optical opacity independently.
    let foamLight = srgbToLinear(texel.rgb) * m.color.rgb * camExposure;
    let opacity = select(texel.a * m.alpha.w, 1.0, m.factors.w != 0.0);
    return vec4<f32>(applyUe4ExponentialHeightFog(foamLight, -v.viewVec, L), opacity);
  }

  var albedo = srgbToLinear(texel.rgb) * m.color.rgb;
  var Ngeom = vec3<f32>(v.color.w, v.toonUV.x, v.toonUV.y);
  let nLen = length(Ngeom);
  if nLen > 1e-5 { Ngeom = Ngeom / nLen; } else { Ngeom = vec3<f32>(0.0, 1.0, 0.0); }
  if !front { Ngeom = -Ngeom; }

  // Unpack BC3/RGBA8 NormalORM: R=Roughness, G=Ny, B=AO_or_Metallic, A=Nx
  // Neutral fallback [0.78, 0.5, 1.0, 0.5] produces tsNormal=(0, 0, 1), ao=1, metallic=0
  let aggregateVisibility = select(1.0, 1.0 - texel.a * 0.85, isRoad);
  let nx = (normOrm.a * 2.0 - 1.0) * aggregateVisibility;
  let ny = (normOrm.g * 2.0 - 1.0) * aggregateVisibility;
  let nz = sqrt(max(1.0 - nx * nx - ny * ny, 0.0));
  var N = perturbNormalCotangent(Ngeom, dPdx, dPdy, dUdx, dUdy, vec3<f32>(nx, ny, nz));

  // Terrain / cliff macro atlas real-time micro-detail splatting (factors.z == 3.0, or terrain)
  if isTerrain {
    let detGrain = (l1OrDetail.rgb - vec3<f32>(0.5)) * 0.36;
    albedo = max(albedo * (vec3<f32>(1.0) + detGrain), vec3<f32>(0.01));
    let dnx = (l1OrDetail.r - 0.5) * 0.35;
    let dnz = (l1OrDetail.g - 0.5) * 0.35;
    N = normalize(N + vec3<f32>(dnx, 0.0, dnz));
  }

  var rough = clamp(m.color.a * (normOrm.r / 0.78), 0.05, 1.0);
  var ao = clamp(normOrm.b, 0.15, 1.0);
  if isRoad {
    let asphalt = dot(albedo, vec3<f32>(0.2126, 0.7152, 0.0722));
    let trackCompression = clamp(1.0 - asphalt / 0.052, 0.0, 0.35);
    albedo *= 1.0 + (normOrm.b - 128.0 / 255.0) * 1.18 * (1.0 - texel.a);
    rough = mix(clamp(normOrm.r - 0.23 * trackCompression, 0.45, 0.85), 0.34, texel.a);
    ao = 1.0;
  }
  var metallic = clamp(m.uv.w - 1.0, 0.0, 1.0);
  var specScalar = select(clamp(m.uv.w, 0.0, 1.0), 0.5, m.uv.w > 1.0);

  let viewDist = length(v.viewVec);
  var V = vec3<f32>(0.0, 1.0, 0.0);
  if viewDist > 1e-5 { V = v.viewVec / viewDist; }

  let isWater = m.factors.z > 0.5 && m.factors.z < 1.5;
  let isFoliage = m.factors.z > 1.5 && m.factors.z < 2.5;
  if isFoliage {
    ao = clamp(v.actorNormal.x, 0.56, 1.0);
    rough = max(rough, 0.85);
    specScalar = min(specScalar, 0.08);
    metallic = 0.0;
  }
  if isWater {
    albedo = srgbToLinear(texel.rgb) * m.color.rgb;
    N = proceduralWaterNormal(wp.xz, driftGlobals.sunDirAndTime.w);
    rough = 0.065;
    ao = 1.0;
  }

  // L0 holds Lightmass bounce plus stationary sky. L1 adjusts the bounce for normal maps.
  var indirect = stationarySkyDiffuse(N);
  var bakedShadow = 1.0;
  if v.color.z > 0.5 {
    indirect = (lmSample.rgb * lmSample.rgb) * 16.0;
    bakedShadow = lmSample.a;
    if !isTerrain && l1OrDetail.a > 0.02 {
      let l1Dir = normalize(l1OrDetail.rgb * 2.0 - vec3<f32>(1.0));
      let l1Weight = l1OrDetail.a;
      let shMod = clamp(1.0 + dot(N - Ngeom, l1Dir) * l1Weight * 1.35, 0.42, 1.75);
      indirect *= shMod;
    }
  }
  indirect *= ao;

  // Combine baked stationary distance-field shadow with real-time 2048x2048 kart/local PCF shadow!
  let localShadow = sampleLocalSunShadow(v.sunShadowCoord);
  let shadow = min(bakedShadow, localShadow);

  let sunIrr = driftGlobals.sunColorAndShadowRadius.rgb;
  let nl = max(dot(N, L), 0.0);
  var transmission = vec3<f32>(0.0);
  var diffTerm = nl * shadow;
  if isFoliage {
    let normalSun = dot(N, L);
    let wrapFront = clamp((normalSun + 0.20) / 1.20, 0.0, 1.0);
    let wrapBack = clamp((0.5 - normalSun) / 1.5, 0.18, 1.0);
    let canopySun = sunIrr * (0.07 + 0.11 * shadow) * wrapBack * ao;
    let canopySky = dot(indirect, vec3<f32>(0.2126, 0.7152, 0.0722)) * 0.30;
    let subsurface = m.extra[1];
    let tint = clamp(subsurface.rgb, vec3<f32>(0.0), vec3<f32>(1.0));
    let leafColor = select(srgbToLinear(texel.rgb) * tint,
      pow(max(albedo, vec3<f32>(0.0)), vec3<f32>(1.45)), all(tint >= vec3<f32>(0.98)));
    transmission = leafColor * (canopySun + vec3<f32>(canopySky)) * subsurface.a;
    diffTerm = wrapFront * shadow;
  }

  let f0 = mix(vec3<f32>(0.08 * specScalar), albedo, metallic);
  let diffuseAlbedo = albedo * (1.0 - metallic);
  let H = (L + V) / max(length(L + V), 1e-5);
  let nh = max(dot(N, H), 0.0);
  let nv = max(dot(N, V), 0.02);
  let a = rough * rough;
  let a2 = max(a * a, 0.0004);
  let denom = nh * nh * (a2 - 1.0) + 1.0;
  let D = a2 / max(3.14159265 * denom * denom, 1e-5);
  let k = (rough + 1.0) * (rough + 1.0) * 0.125;
  let G = (nl / (nl * (1.0 - k) + k)) * (nv / (nv * (1.0 - k) + k));
  let F = f0 + (vec3<f32>(1.0) - f0) * pow(1.0 - max(dot(V, H), 0.0), 5.0);
  let spec = sunIrr * (D * G * F / max(4.0 * nl * nv, 1e-4)) * nl * shadow;

  // Split-sum Lazarov EnvBRDFApprox + Octahedral Roughness-Mip IBL
  let c0 = vec4<f32>(-1.0, -0.0275, -0.572, 0.022);
  let c1 = vec4<f32>(1.0, 0.0425, 1.04, -0.04);
  let rEnv = rough * c0 + c1;
  let a004 = min(rEnv.x * rEnv.x, exp2(-9.28 * nv)) * rEnv.x + rEnv.y;
  let envCoefficients = rEnv.zw + vec2<f32>(-1.04, 1.04) * a004;
  let envBrdf = max(f0 * envCoefficients.x
    + vec3<f32>(envCoefficients.y * clamp(50.0 * f0.y, 0.0, 1.0)), vec3<f32>(0.0));
  let R = reflect(-V, N);
  let iblRad = sampleOctahedralIbl(R, rough);
  let specAo = clamp(pow(nv + ao, exp2(-16.0 * rough - 1.0)) - 1.0 + ao, 0.15, 1.0);
  // Authored captures already contain the local environment's occlusion and
  // composite sky through its uncovered directions. The sun mask affects direct light.
  let probeVisibility = select(0.35 + 0.65 * bakedShadow, 1.0, m.extra[2].w > 0.5);
  let envRefl = iblRad * envBrdf * specAo * probeVisibility * select(1.0, 0.18, isFoliage);

  var opacity = select(texel.a * m.alpha.w, 1.0, isRoad || m.factors.w != 0.0);
  // The baked term already includes diffuse irradiance; direct light uses Lambert's BRDF.
  let directDiffuse = sunIrr * diffTerm * (1.0 / 3.14159265);
  let emissive = srgbToLinear(emissiveTexel.rgb) * m.extra[3].z;
  var hdr = max((diffuseAlbedo * (vec3<f32>(1.0) - envBrdf) * (indirect + directDiffuse) + transmission + spec + envRefl + emissive) * camExposure, vec3<f32>(0.0));
  if isWater {
    let fresnel = 0.02 + 0.98 * pow(1.0 - nv, 5.0);
    let reflected = iblRad * (0.6 + 0.4 * bakedShadow);
    let shallow = albedo * (vec3<f32>(0.32) + indirect * 0.22 + directDiffuse * 0.22);
    hdr = (mix(shallow, reflected, fresnel) + spec) * camExposure;
    opacity = mix(opacity, 1.0, fresnel);
  }
  if m.fogColor.w > 0.5 {
    hdr = applyUe4ExponentialHeightFog(hdr, -v.viewVec, L);
  }

  hdr = mix(hdr, pow(max(m.extra[7].rgb, vec3<f32>(0.0)), vec3<f32>(2.2)), m.extra[7].a);
  return vec4<f32>(hdr, opacity);
}

fn displayTextureToLinear(color:vec4<f32>)->vec4<f32> {
  return vec4<f32>(pow(max(color.rgb, vec3<f32>(0.0)), vec3<f32>(2.2)), color.a);
}

fn shadeFragment(v:Fragment, front:bool)->vec4<f32> {
  let kind = materialKind();
  if kind == 8.0 || kind == 9.0 {
    return shadeDriftPbr(v, front);
  }
  if kind == 2.0 { return displayTextureToLinear(v.color); }
  if kind == 3.0 || kind == 6.0 { return displayTextureToLinear(textureSample(image, imageSampler, v.uv) * v.color); }
  if kind == 4.0 { return displayTextureToLinear(textureSample(image, imageSampler, v.uv)); }

  var primary = v.color;
  if m.stage.w != 0.0 { primary = m.color; }
  let texel = textureSample(image, imageSampler, v.uv);
  var source = primary;
  if m.stage.y != 0.0 {
    if m.stage.z == 4.0 {
      if m.factors.x == 1.0 { source = texel * primary; }
    } else {
      source = vec4<f32>(texel.rgb, texel.a * m.alpha.w);
    }
  }
  if kind == 1.0 || kind == 7.0 {
    let environment = textureSample(toonImage, toonSampler, v.toonUV);
    source = texel * environment;
    if kind == 7.0 && m.extra[1].w != 0.0 {
      source = vec4<f32>(clamp(texel.rgb + environment.rgb - vec3<f32>(0.5), vec3<f32>(0.0), vec3<f32>(1.0)), texel.a);
    }
  }
  if alphaEnabled() && !alphaPass(source.a) { discard; }
  var color = clamp(source.rgb * m.factors.z, vec3<f32>(0.0), vec3<f32>(1.0));

  if kind == 1.0 || kind == 7.0 {
    // Drift carries road skylight RGB and baked shadow coverage in the actor uniform.
    let shade = clamp(m.extra[7].a, 0.0, 1.0);
    let N = v.actorNormal / max(length(v.actorNormal), 1e-5);
    let V = v.viewVec / max(length(v.viewVec), 1e-5);
    let sun = max(dot(N, driftGlobals.sunDirAndTime.xyz), 0.0);
    let sky = sampleOctahedralIbl(reflect(-V, N), 0.63);
    let fresnel = pow(1.0 - clamp(dot(N, V), 0.0, 1.0), 3.0);
    let ambient = vec3<f32>(0.50, 0.60, 0.74) + 0.15 * m.extra[7].rgb;
    let direct = vec3<f32>(1.0) + sun * vec3<f32>(0.22, 0.17, 0.11);
    let exposure = clamp(driftGlobals.cameraPosAndExposure.w, 1.0, 1.25);
    let linear = pow(color, vec3<f32>(2.2)) * mix(direct, ambient, shade) * exposure;
    let reflected = min(sky, vec3<f32>(1.0)) * (0.012 + 0.026 * fresnel);
    color = pow(clamp(linear + reflected, vec3<f32>(0.0), vec3<f32>(1.0)), vec3<f32>(1.0 / 2.2));
  }

  var fog = 0.0;
  if fogMode() == 3.0 { fog = clamp((v.fog.x - m.fog.x) / (m.fog.y - m.fog.x), 0.0, 1.0); }
  else if fogMode() == 1.0 { fog = 1.0 - exp(-m.fog.z * v.fog.x); }
  else if fogMode() == 2.0 { fog = 1.0 - exp(-m.fog.z * m.fog.z * v.fog.y * v.fog.y); }

  if kind != 1.0 && kind != 7.0 {
    color = mix(color, m.extra[7].rgb, m.extra[7].a);
  }
  color = mix(color, m.fogColor.rgb, fog);
  return displayTextureToLinear(vec4<f32>(color, select(source.a, 1.0, m.factors.w != 0.0)));
}

@fragment fn fragment(v:Fragment, @builtin(front_facing) front:bool)->@location(0) vec4<f32> {
  let color = shadeFragment(v, front);
  return vec4<f32>(color.rgb * driftGlobals.atmosphereAndStorage.y, color.a);
}

fn shadeSkin(v:Vertex, s:SkinVertex)->Fragment {
  var p = s.position; var n = s.normal;
  let a = u32(s.influence.x); let b = u32(s.influence.y);
  if a < 24u { p = (bones[a] * vec4<f32>(s.position, 1.0)).xyz; n = (bones[a] * vec4<f32>(s.normal, 0.0)).xyz; }
  if b != 65535u {
    var p1 = s.position; var n1 = s.normal;
    if b < 24u { p1 = (bones[b] * vec4<f32>(s.position, 1.0)).xyz; n1 = (bones[b] * vec4<f32>(s.normal, 0.0)).xyz; }
    p = p * s.influence.z + p1 * s.influence.w;
    n = n * s.influence.z + n1 * s.influence.w;
  }
  var out = v; out.position = p; out.normal = n;
  return shadeVertex(out);
}

@vertex fn vertex(v:Vertex)->Fragment { return shadeVertex(v); }
@vertex fn vertex_gpu(v:Vertex, s:SkinVertex)->Fragment { return shadeSkin(v, s); }
@vertex fn vertex_target(v:Vertex)->Fragment { var o = shadeVertex(v); o.position = scopeViewport(o.position); o.position.y = -o.position.y; return o; }
@vertex fn vertex_gpu_target(v:Vertex, s:SkinVertex)->Fragment { var o = shadeSkin(v, s); o.position = scopeViewport(o.position); o.position.y = -o.position.y; return o; }
