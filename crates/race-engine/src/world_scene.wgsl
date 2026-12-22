// Immutable material capabilities are pipeline constants. Negative means the
// independent original uniform-driven shader, retained for measured A/B.
override MATERIAL_KIND:f32=-1.0;
override ALPHA_TEST:f32=-1.0;
override FOG_MODE:f32=-1.0;
struct Camera { projection:mat4x4<f32> }
struct Object { modelView:mat4x4<f32>, clientWorld:mat4x4<f32>, clientInverse:mat4x4<f32> }
struct Material { color:vec4<f32>, uv:vec4<f32>, stage:vec4<f32>, alpha:vec4<f32>, factors:vec4<f32>, fogColor:vec4<f32>, fog:vec4<f32>, reserved:vec4<f32>, extra:array<vec4<f32>,8> }
@group(0) @binding(0) var image:texture_2d<f32>;
@group(0) @binding(1) var imageSampler:sampler;
@group(0) @binding(2) var toonImage:texture_2d<f32>;
@group(0) @binding(3) var toonSampler:sampler;
@group(1) @binding(0) var<uniform> cameraData:Camera;
@group(1) @binding(1) var<uniform> objectData:Object;
@group(1) @binding(2) var<uniform> m:Material;
@group(3) @binding(0) var<uniform> viewportTransform:vec4<f32>;
fn scopeViewport(position:vec4<f32>)->vec4<f32>{if all(viewportTransform==vec4<f32>(1.0,1.0,0.0,0.0)){return position;}return vec4<f32>(position.xy*viewportTransform.xy+position.ww*viewportTransform.zw,position.zw);}
fn materialKind()->f32 {if MATERIAL_KIND>=0.0{return MATERIAL_KIND;}return m.reserved.x;}
fn alphaEnabled()->bool {if ALPHA_TEST>=0.0{return ALPHA_TEST!=0.0;}return m.alpha.x!=0.0;}
fn fogMode()->f32 {if FOG_MODE>=0.0{return FOG_MODE;}return m.fogColor.w;}

struct Vertex { @location(0) position:vec3<f32>, @location(1) uv:vec2<f32>, @location(2) color:vec4<f32>, @location(3) normal:vec3<f32> }
struct Fragment { @builtin(position) position:vec4<f32>, @location(0) uv:vec2<f32>, @location(1) color:vec4<f32>, @location(2) fog:vec2<f32>, @location(3) toonUV:vec2<f32>, @location(4) viewVec:vec3<f32> }
fn shadeVertex(v:Vertex)->Fragment {
 var o:Fragment;let mv=objectData.modelView*vec4<f32>(v.position,1.0);let clip=cameraData.projection*mv;o.position=vec4<f32>(clip.xy,(clip.z+clip.w)*0.5,clip.w);o.uv=v.uv;o.viewVec=vec3<f32>(0.0);
 if materialKind()==8.0 {
  let wp=(objectData.clientWorld*vec4<f32>(v.position,1.0)).xyz;
  let wnRaw=(objectData.clientWorld*vec4<f32>(v.normal,0.0)).xyz;
  let wnLen=length(wnRaw);
  var wn=vec3<f32>(0.0,1.0,0.0);if wnLen>1e-6{wn=wnRaw/wnLen;}
  if m.uv.z>0.0 {o.uv=wp.xz/m.uv.z;} else {o.uv=v.uv*m.uv.xy;}
  o.color=vec4<f32>(v.color.xyz,wn.x);o.toonUV=wn.yz;o.viewVec=m.extra[2].xyz-wp;o.fog=vec2<f32>(-mv.z,length(mv.xyz));return o;
 }
 if m.factors.y!=0.0 { let c=cos(m.stage.x);let s=sin(m.stage.x);let x=v.uv.x-0.5-m.uv.x;let y=v.uv.y-0.5-m.uv.y;o.uv=vec2<f32>(0.5+c*m.uv.z*x-s*m.uv.w*y,0.5-s*m.uv.z*x-c*m.uv.w*y); }
 o.toonUV=vec2<f32>(0.0);if materialKind()==1.0||(materialKind()==7.0&&m.extra[2].w!=0.0) {let direction=-vec3<f32>(objectData.clientWorld[0].z,objectData.clientWorld[1].z,objectData.clientWorld[2].z)/length(objectData.clientWorld[0].xyz);o.toonUV=vec2<f32>(m.reserved.w*(dot(v.normal,direction)+m.reserved.y),m.reserved.z);}
 if materialKind()==7.0&&m.extra[2].w==0.0 {let eyeObject=(objectData.clientInverse*vec4<f32>(m.extra[2].xyz,1.0)).xyz;let incidentDelta=m.extra[1].xyz-eyeObject;let incidentLength=length(incidentDelta);var incidentObject=vec3<f32>(1.0);if incidentLength!=0.0{incidentObject=incidentDelta/incidentLength;}let reflectedObject=incidentObject-2.0*dot(v.normal,incidentObject)*v.normal;let reflectedClient=(objectData.clientWorld*vec4<f32>(reflectedObject,0.0)).xyz;o.toonUV=0.5*(reflectedClient.xy+vec2<f32>(1.0))+m.extra[3].xy;}
 if materialKind()==2.0 {let w=1.0/v.uv.x;let ndc=vec3<f32>(2.0*v.position.x/m.extra[0].x-1.0,1.0-2.0*v.position.y/m.extra[0].y,2.0*v.position.z-1.0);o.position=vec4<f32>(ndc.xy*w,((ndc.z+1.0)*0.5)*w,w);}
 if materialKind()==3.0||materialKind()==4.0 {o.position=vec4<f32>(v.position.xy,(v.position.z+1.0)*0.5,1.0);}
 if materialKind()==5. {var position=objectData.modelView[3];let scale=vec2<f32>(length(objectData.clientWorld[0].xyz),length(objectData.clientWorld[1].xyz));let xy=v.position.xy*scale;
 let c=cos(m.reserved.y);let s=sin(m.reserved.y);
 position.x+=c*xy.x-s*xy.y;position.y+=s*xy.x+c*xy.y;let clip=cameraData.projection*position;o.position=vec4<f32>(clip.xy,(clip.z+clip.w)*0.5,clip.w);o.fog=vec2<f32>(-position.z,length(position.xyz));o.color=v.color;return o;}
 o.color=v.color;o.fog=vec2<f32>(-mv.z,length(mv.xyz));return o;
}
fn alphaPass(value:f32)->bool { let a=m.alpha.y;let r=m.alpha.z;if a==1.0{return false;}if a==2.0{return value<r;}if a==3.0{return value==r;}if a==4.0{return value<=r;}if a==5.0{return value>r;}if a==6.0{return value!=r;}if a==7.0{return value>=r;}return true; }
fn shadeDriftLightmap(v:Fragment,front:bool)->vec4<f32> {
 let texel=textureSample(image,imageSampler,v.uv);
 let lmSample=textureSample(toonImage,toonSampler,v.color.xy);
 if m.factors.x>0.5 {return vec4<f32>(texel.rgb,1.0);}
 if alphaEnabled()&&!alphaPass(texel.a){discard;}
 var albedo=pow(max(texel.rgb,vec3<f32>(0.0)),vec3<f32>(2.2))*m.color.rgb;
 var N=vec3<f32>(v.color.w,v.toonUV.x,v.toonUV.y);let nLen=length(N);if nLen>1e-5{N=N/nLen;}else{N=vec3<f32>(0.0,1.0,0.0);}
 if !front {N=-N;}
 var V=v.viewVec;let vLen=length(V);if vLen>1e-5{V=V/vLen;}else{V=vec3<f32>(0.0,1.0,0.0);}
 var L=vec3<f32>(m.reserved.y,m.reserved.z,m.stage.x);let lLen=length(L);if lLen>1e-5{L=L/lLen;}else{L=vec3<f32>(0.45,0.82,0.36);}
 var indirect=mix(vec3<f32>(0.24,0.25,0.28),vec3<f32>(0.48,0.60,0.80),clamp(N.y*0.5+0.5,0.0,1.0));
 var shadow=1.0;
 if v.color.z>0.5 {
  indirect=(lmSample.rgb*lmSample.rgb)*16.0;
  shadow=lmSample.a;
 }
 let sunIrr=vec3<f32>(1.68,1.55,1.38);
 let sunSpecRad=vec3<f32>(4.95,4.58,4.08);
 let nl=max(dot(N,L),0.0);
 var diffTerm=nl*shadow;
 if m.factors.z>1.5 {
  let wrap=clamp((dot(N,L)+0.45)/1.45,0.0,1.0);
  let trans=pow(clamp(dot(V,-L),0.0,1.0),2.0)*0.24;
  diffTerm=(wrap+trans)*(0.18+0.82*shadow);
 }
 let rough=clamp(m.color.a,0.08,1.0);
 let f0=vec3<f32>(0.08*clamp(m.uv.w,0.0,1.0));
 let H=normalize(L+V);
 let nh=max(dot(N,H),0.0);
 let nv=max(dot(N,V),0.02);
 let a=rough*rough;
 let a2=max(a*a,0.0004);
 let denom=nh*nh*(a2-1.0)+1.0;
 let D=a2/max(3.14159265*denom*denom,1e-5);
 let k=(rough+1.0)*(rough+1.0)*0.125;
 let G=(nl/(nl*(1.0-k)+k))*(nv/(nv*(1.0-k)+k));
 let F=f0+(vec3<f32>(1.0)-f0)*pow(1.0-max(dot(V,H),0.0),5.0);
 let spec=sunSpecRad*(D*G*F/max(4.0*nl*nv,1e-4))*nl*shadow;
 let c0=vec4<f32>(-1.0,-0.0275,-0.572,0.022);
 let c1=vec4<f32>(1.0,0.0425,1.04,-0.04);
 let rEnv=rough*c0+c1;
 let a004=min(rEnv.x*rEnv.x,exp2(-9.28*nv))*rEnv.x+rEnv.y;
 let envBrdf=max(f0*a004+vec3<f32>(rEnv.z*a004+rEnv.w)*clamp(50.0*f0.y,0.0,1.0),vec3<f32>(0.0));
 let R=reflect(-V,N);
 let skyEnv=mix(vec3<f32>(0.24,0.22,0.21),vec3<f32>(0.36,0.54,0.84),clamp(R.y*0.5+0.5,0.0,1.0));
 var envRefl=skyEnv*envBrdf*(0.35+0.65*shadow);
 if m.factors.z>0.5 && m.factors.z<1.5 {
  let fresnel=pow(1.0-nv,4.0);
  envRefl=mix(vec3<f32>(0.54,0.70,0.90),vec3<f32>(0.18,0.46,0.86),clamp(R.y,0.0,1.0))*(0.22+0.78*fresnel);
  albedo=mix(albedo,vec3<f32>(0.02,0.14,0.26),0.55);
 }
 var hdr=max((albedo*(vec3<f32>(1.0)-envBrdf)*(indirect+sunIrr*diffTerm)+spec+envRefl)*m.reserved.w,vec3<f32>(0.0));
 let lumaHdr=dot(hdr,vec3<f32>(0.2126,0.7152,0.0722));
 hdr=max(mix(vec3<f32>(lumaHdr),hdr,1.08),vec3<f32>(0.0));
 let mapped=clamp((hdr*(2.51*hdr+0.03))/(hdr*(2.43*hdr+0.59)+0.14),vec3<f32>(0.0),vec3<f32>(1.0));
 var color=mix(vec3<f32>(0.018),vec3<f32>(1.0),pow(mapped,vec3<f32>(1.0/2.2)));
 var fog=0.0;
 if fogMode()==3.0{fog=clamp((v.fog.x-m.fog.x)/(m.fog.y-m.fog.x),0.0,1.0);}else if fogMode()==1.0{fog=1.0-exp(-m.fog.z*v.fog.x);}else if fogMode()==2.0{fog=1.0-exp(-m.fog.z*m.fog.z*v.fog.y*v.fog.y);}
 color=mix(color,m.extra[7].rgb,m.extra[7].a);
 color=mix(color,m.fogColor.rgb,fog);
 return vec4<f32>(color,select(texel.a*m.alpha.w,1.0,m.factors.w!=0.0));
}
@fragment fn fragment(v:Fragment,@builtin(front_facing) front:bool)->@location(0) vec4<f32> {
 // Static content uses a linear factor and hardware sRGB sampling. The
 // world target holds display values, and opaque PNGs ignore image alpha.
 if materialKind()==10.0 {
  let rgb=textureSample(image,imageSampler,v.uv).rgb*v.color.rgb;
  let high=1.055*pow(rgb,vec3<f32>(1.0/2.4))-0.055;
  return vec4<f32>(select(high,rgb*12.92,rgb<=vec3<f32>(0.0031308)),1.0);
 }
 if materialKind()==8.0 {return shadeDriftLightmap(v,front);}
 if materialKind()==2.0 {return v.color;}
 if materialKind()==3.0||materialKind()==6.0 {return textureSample(image,imageSampler,v.uv)*v.color;}
 if materialKind()==4.0 {return textureSample(image,imageSampler,v.uv);}
 var primary=v.color;if m.stage.w!=0.0{primary=m.color;}var source=primary;
 // Uniform material state determines whether a base sample can affect color
 // or alpha. Toon and environment materials consume it independently.
 var texel=vec4<f32>(0.0);
 if materialKind()==1.0 || materialKind()==7.0 || (m.stage.y!=0.0 && (m.stage.z!=4.0 || m.factors.x==1.0)) {
  texel=textureSample(image,imageSampler,v.uv);
 }
 if m.stage.y!=0.0 {if m.stage.z==4.0 {if m.factors.x==1.0{source=texel*primary;}}else{source=vec4<f32>(texel.rgb,texel.a*m.alpha.w);}}
 if materialKind()==1.0||materialKind()==7.0 {let environment=textureSample(toonImage,toonSampler,v.toonUV);source=texel*environment;if materialKind()==7.0&&m.extra[1].w!=0.0{source=vec4<f32>(clamp(texel.rgb+environment.rgb-vec3<f32>(0.5),vec3<f32>(0.0),vec3<f32>(1.0)),texel.a);}}
 if alphaEnabled()&&!alphaPass(source.a){discard;}
 var color=clamp(source.rgb*m.factors.z,vec3<f32>(0.0),vec3<f32>(1.0));var fog=0.0;
 if fogMode()==3.0{fog=clamp((v.fog.x-m.fog.x)/(m.fog.y-m.fog.x),0.0,1.0);}else if fogMode()==1.0{fog=1.0-exp(-m.fog.z*v.fog.x);}else if fogMode()==2.0{fog=1.0-exp(-m.fog.z*m.fog.z*v.fog.y*v.fog.y);}
 // Match basic/toon opaquePass: test authored alpha first, then publish opaque
 // coverage when blending is disabled. Otherwise zero-alpha texels punch
 // holes in an opaque surface when its render target is composited later.
 color=mix(color,m.extra[7].rgb,m.extra[7].a);
 color=mix(color,m.fogColor.rgb,fog);return vec4<f32>(color,select(source.a,1.0,m.factors.w!=0.0));
}

@group(2) @binding(0) var<uniform> bones:array<mat4x4<f32>,24>;
struct SkinVertex { @location(4) position:vec3<f32>,@location(5) normal:vec3<f32>,@location(6) influence:vec4<f32> }
@vertex fn vertex(v:Vertex)->Fragment {return shadeVertex(v);}
fn shadeSkin(v:Vertex,s:SkinVertex)->Fragment {
 var p=s.position;var n=s.normal;let a=u32(s.influence.x);let b=u32(s.influence.y);
 if a<24u {p=(bones[a]*vec4<f32>(s.position,1.0)).xyz;n=(bones[a]*vec4<f32>(s.normal,0.0)).xyz;}
 if b!=65535u {var p1=s.position;var n1=s.normal;if b<24u{p1=(bones[b]*vec4<f32>(s.position,1.0)).xyz;n1=(bones[b]*vec4<f32>(s.normal,0.0)).xyz;}p=p*s.influence.z+p1*s.influence.w;n=n*s.influence.z+n1*s.influence.w;}
 var out=v;out.position=p;out.normal=n;return shadeVertex(out);
}

@vertex fn vertex_gpu(v:Vertex,s:SkinVertex)->Fragment {return shadeSkin(v,s);}
@vertex fn vertex_target(v:Vertex)->Fragment {var o=shadeVertex(v);o.position=scopeViewport(o.position);o.position.y=-o.position.y;return o;}
@vertex fn vertex_gpu_target(v:Vertex,s:SkinVertex)->Fragment {var o=shadeSkin(v,s);o.position=scopeViewport(o.position);o.position.y=-o.position.y;return o;}
