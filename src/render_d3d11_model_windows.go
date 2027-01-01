// Direct3D 11 3D model pipeline (glTF stages).
//
// Port of shaders/model.vert.glsl and shaders/model.frag.glsl (GL33 path).
// First increment: full vertex pipeline (skinning, morph targets, outline),
// PBR direct lighting with the 4 punctual lights, alpha cutout/blend,
// PalFX. Not yet supported: shadows, image-based lighting (environment
// cube maps) and the cubemap-generation passes (RenderCubeMap/RenderFiltered
// CubeMap/RenderLUT stay no-ops, so environmentIntensity is ignored).
//
// GL keeps the vertex attributes as separate arrays (structure-of-arrays)
// and points each attribute at a different offset of one buffer. D3D11
// input layouts need interleaved vertices, so SetModelPipeline repacks the
// current primitive's SoA blob into a dynamic interleaved vertex buffer.
package main

import (
	"os"
	"syscall"
	"time"
	"unsafe"

	mgl "github.com/go-gl/mathgl/mgl32"

	"github.com/ikemen-engine/Ikemen-GO/src/internal/d3d11abi"
)

// clearModelDepth clears the model depth buffer. ClearDepthStencilView takes
// a FLOAT Depth argument, which syscall.SyscallN cannot pass (Windows x64
// expects it in XMM3): the d3d11abi asm stub performs the call.
func (r *Renderer_D3D11) clearModelDepth() {
	if r.modelDSV == nil || r.ctx == nil {
		return
	}
	d3d11abi.ClearDepthStencilView(r.ctx.Vtbl.ClearDepthStencilView, uintptr(unsafe.Pointer(r.ctx)),
		uintptr(r.modelDSV), 1 /*D3D11_CLEAR_DEPTH*/, 0x3F800000 /*1.0f*/, 0)
}

// Independent diagnostic switches (all off by default):
//
//	IKEMEN_MODEL_DEBUG=1          verbose model draw logs only
//	IKEMEN_MODEL_DEBUG_COVERAGE=1 solid magenta pixel shader (coverage test)
//	IKEMEN_MODEL_DEBUG_NO_DEPTH=1 disable the depth test
//	IKEMEN_MODEL_DEBUG_NO_CULL=1  disable back-face culling
var (
	d3dModelDebugCoverage = os.Getenv("IKEMEN_MODEL_DEBUG_COVERAGE") != ""
	d3dModelDebugNoDepth  = os.Getenv("IKEMEN_MODEL_DEBUG_NO_DEPTH") != ""
	d3dModelDebugNoCull   = os.Getenv("IKEMEN_MODEL_DEBUG_NO_CULL") != ""
)

const d3d11ModelHLSL = `
cbuffer ModelCB : register(b0) {
	float4x4 model;
	float4x4 view;
	float4x4 projection;
	float4x4 normalMatrix;
	float4x4 lightMatrices[4];
	float4 cameraPosition;    // xyz = eye position, w = meshOutline
	float4 frameParams;       // x = gray, y = hue, z = neg
	float4 addColor;
	float4 multColor;
	float4 counts;            // x = numJoints, y = numTargets, z = morphDim, w = numVertices
	float4 morphTargetWeight[2];
	float4 morphTargetOffset;
	float4 flags;             // useTexture, useNormalMap, useMetallicRoughnessMap, useEmissionMap
	float4 flags2;            // unlit, enableAlpha, alphaThreshold, ambientOcclusionStrength
	float4 baseColorFactor;
	float4 emission;          // rgb
	float4 misc;              // x = metallic, y = roughness
	float4x4 texTransform;
	float4x4 normalMapTransform;
	float4x4 metallicRoughnessMapTransform;
	float4x4 ambientOcclusionMapTransform;
	float4x4 emissionMapTransform;
	float4 lights[4][4];      // per light: [0] direction+range, [1] color+intensity, [2] position+innerCone, [3] outerCone,type,bias,far
	float4x4 environmentRotation;
	float4 envParams;
};

// --- Vertex shader -------------------------------------------------------

Texture2D<float4> jointMatrices : register(t0);
Texture2D<float4> morphTargetValues : register(t1);
SamplerState vsSamp : register(s0);

struct VSIn {
	float3 position : POSITION;
	float2 uv : TEXCOORD0;
	float3 normalIn : NORMAL;
	float4 tangentIn : TANGENT;
	float4 vertColor : COLOR0;
	float4 joints_0 : BLENDINDICES0;
	float4 weights_0 : BLENDWEIGHT0;
	float4 joints_1 : BLENDINDICES1;
	float4 weights_1 : BLENDWEIGHT1;
	float4 outlineAttributeIn : TEXCOORD1;
};

struct VSOut {
	float4 pos : SV_POSITION;
	float2 texcoord : TEXCOORD0;
	float3 normal : TEXCOORD1;
	float3 tangent : TEXCOORD2;
	float3 bitangent : TEXCOORD3;
	float4 vColor : COLOR0;
	float3 worldSpacePos : TEXCOORD4;
};

float4 jointSample(float index, float col, float numJoints) {
	return jointMatrices.SampleLevel(vsSamp, float2((col + 0.5) / 6.0, (index + 0.5) / numJoints), 0);
}

float4x4 getMatrixFromTexture(float index, float numJoints) {
	float4 c0 = jointSample(index, 0.0, numJoints);
	float4 c1 = jointSample(index, 1.0, numJoints);
	float4 c2 = jointSample(index, 2.0, numJoints);
	return float4x4(c0, c1, c2, float4(0.0, 0.0, 0.0, 1.0));
}

float4x4 getNormalMatrixFromTexture(float index, float numJoints) {
	float4 c0 = jointSample(index, 3.0, numJoints);
	float4 c1 = jointSample(index, 4.0, numJoints);
	float4 c2 = jointSample(index, 5.0, numJoints);
	return float4x4(c0, c1, c2, float4(0.0, 0.0, 0.0, 1.0));
}

VSOut VSMain(VSIn vin, uint vid : SV_VertexID) {
	VSOut o;
	float numJoints = counts.x;
	float numVerts = counts.w;

	float4 pos = float4(vin.position, 1.0);
	float3 normal = vin.normalIn;
	float3 tangent = vin.tangentIn.xyz;
	float3 bitangent = float3(0.0, 0.0, 0.0);
	float2 texcoord = vin.uv;
	float4 vColor = vin.vertColor;
	float4 outlineAttribute = vin.outlineAttributeIn;

	float wsum = vin.weights_0.x + vin.weights_0.y + vin.weights_0.z + vin.weights_0.w
		+ vin.weights_1.x + vin.weights_1.y + vin.weights_1.z + vin.weights_1.w;
	bool useJoint0 = wsum > 0.001;
	bool useJoint1 = (vin.weights_1.x + vin.weights_1.y + vin.weights_1.z + vin.weights_1.w) > 0.001;

	if (morphTargetWeight[0].x != 0.0 || morphTargetWeight[0].y != 0.0 || morphTargetWeight[0].z != 0.0 || morphTargetWeight[0].w != 0.0) {
		int numTargets = int(counts.y + 0.5);
		float dim = counts.z;
		for (int idx = 0; idx < numTargets; ++idx) {
			float fIdx = float(idx);
			float i = fIdx * numVerts + float(vid);
			float2 xy = float2((i + 0.5) / dim - floor(i / dim), (floor(i / dim) + 0.5) / dim);
			float4 w = (idx < 4) ? morphTargetWeight[0] : morphTargetWeight[1];
			int m = idx - (idx / 4) * 4;
			float weight = (m == 0) ? w.x : (m == 1) ? w.y : (m == 2) ? w.z : w.w;
			float4 mSample = morphTargetValues.SampleLevel(vsSamp, xy, 0);
			if (fIdx < morphTargetOffset.x) pos += weight * mSample;
			else if (fIdx < morphTargetOffset.y) normal += weight * mSample.xyz;
			else if (fIdx < morphTargetOffset.z) tangent += weight * mSample.xyz;
			else if (fIdx < morphTargetOffset.w) texcoord += weight * mSample.xy;
			else vColor += weight * mSample;
		}
	}

	float4 tmp2;
	if (useJoint0) {
		float4x4 jm = vin.weights_0.x * getMatrixFromTexture(vin.joints_0.x, numJoints)
			+ vin.weights_0.y * getMatrixFromTexture(vin.joints_0.y, numJoints)
			+ vin.weights_0.z * getMatrixFromTexture(vin.joints_0.z, numJoints)
			+ vin.weights_0.w * getMatrixFromTexture(vin.joints_0.w, numJoints);
		float4x4 jnm = vin.weights_0.x * getNormalMatrixFromTexture(vin.joints_0.x, numJoints)
			+ vin.weights_0.y * getNormalMatrixFromTexture(vin.joints_0.y, numJoints)
			+ vin.weights_0.z * getNormalMatrixFromTexture(vin.joints_0.z, numJoints)
			+ vin.weights_0.w * getNormalMatrixFromTexture(vin.joints_0.w, numJoints);
		if (useJoint1) {
			jm += vin.weights_1.x * getMatrixFromTexture(vin.joints_1.x, numJoints)
				+ vin.weights_1.y * getMatrixFromTexture(vin.joints_1.y, numJoints)
				+ vin.weights_1.z * getMatrixFromTexture(vin.joints_1.z, numJoints)
				+ vin.weights_1.w * getMatrixFromTexture(vin.joints_1.w, numJoints);
			jnm += vin.weights_1.x * getNormalMatrixFromTexture(vin.joints_1.x, numJoints)
				+ vin.weights_1.y * getNormalMatrixFromTexture(vin.joints_1.y, numJoints)
				+ vin.weights_1.z * getNormalMatrixFromTexture(vin.joints_1.z, numJoints)
				+ vin.weights_1.w * getNormalMatrixFromTexture(vin.joints_1.w, numJoints);
		}
		// Zero-weighted rest pose falls back to identity.
		float js = jm[0][0] + jm[1][1] + jm[2][2] + jm[3][3];
		if (js == 0.0) jm = float4x4(1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1);
		float jns = jnm[0][0] + jnm[1][1] + jnm[2][2] + jnm[3][3];
		if (jns == 0.0) jnm = float4x4(1,0,0,0, 0,1,0,0, 0,0,1,0, 0,0,0,1);
		normal = mul((float3x3)normalMatrix, mul((float3x3)jnm, normal));
		tmp2 = mul(model, mul(jm, pos));
	} else {
		if (normal.x + normal.y + normal.z != 0.0) {
			normal = normalize(mul((float3x3)normalMatrix, normal));
		}
		if (tangent.x + tangent.y + tangent.z != 0.0) {
			tangent = normalize(mul((float3x3)model, tangent));
			bitangent = cross(normal, tangent) * vin.tangentIn.w;
		}
		tmp2 = mul(model, pos);
	}

	if (outlineAttribute.w > 0.0) {
		float3 p = normalize(mul((float3x3)normalMatrix, outlineAttribute.xyz)) * outlineAttribute.w
			* cameraPosition.w * length(cameraPosition.xyz - tmp2.xyz);
		tmp2.xyz += p;
	} else {
		float3 p = normal * cameraPosition.w * length(cameraPosition.xyz - tmp2.xyz);
		tmp2.xyz += p;
	}

	o.pos = mul(projection, mul(view, tmp2));
	o.texcoord = texcoord;
	o.normal = normal;
	o.tangent = tangent;
	o.bitangent = bitangent;
	o.vColor = vColor;
	o.worldSpacePos = tmp2.xyz;
	return o;
}

// --- Pixel shader --------------------------------------------------------

Texture2D tex : register(t0);
Texture2D normalMap : register(t1);
Texture2D metallicRoughnessMap : register(t2);
Texture2D ambientOcclusionMap : register(t3);
Texture2D emissionMap : register(t4);
SamplerState samp : register(s0);

static const float PI = 3.14159265358979;

float clampedDot(float3 x, float3 y) { return clamp(dot(x, y), 0.0, 1.0); }

float3 getLighIntensity(int i, float3 pointToLight) {
	float4 ldir = lights[i][0];
	float4 lcol = lights[i][1];
	float4 lpos = lights[i][2];
	float4 lmore = lights[i][3];
	int type = int(lmore.y + 0.5);
	float range = ldir.w;
	float rangeAttenuation = 1.0;
	float spotAttenuation = 1.0;
	if (type != 0) { // not directional
		float dist = length(pointToLight);
		if (range <= 0.0) {
			rangeAttenuation = 1.0 / max(dist * dist, 1e-8);
		} else {
			float r = dist / range;
			rangeAttenuation = max(min(1.0 - r * r * r * r, 1.0), 0.0) / max(dist * dist, 1e-8);
		}
	}
	if (type == 2) { // spot
		float actualCos = dot(normalize(ldir.xyz), normalize(-pointToLight));
		if (actualCos > lmore.x) {
			if (actualCos < lpos.w) {
				float a = (actualCos - lmore.x) / (lpos.w - lmore.x);
				spotAttenuation = a * a;
			}
		} else {
			spotAttenuation = 0.0;
		}
	}
	return rangeAttenuation * spotAttenuation * lcol.w * lcol.rgb;
}

float3 F_Schlick(float3 f0, float3 f90, float VdotH) {
	return f0 + (f90 - f0) * pow(clamp(1.0 - VdotH, 0.0, 1.0), 5.0);
}

float V_GGX(float NdotL, float NdotV, float alphaRoughness) {
	float a2 = alphaRoughness * alphaRoughness;
	float GGXV = NdotL * sqrt(NdotV * NdotV * (1.0 - a2) + a2);
	float GGXL = NdotV * sqrt(NdotL * NdotL * (1.0 - a2) + a2);
	float GGX = GGXV + GGXL;
	if (GGX > 0.0) return 0.5 / GGX;
	return 0.0;
}

float D_GGX(float NdotH, float alphaRoughness) {
	float a2 = alphaRoughness * alphaRoughness;
	float f = (NdotH * NdotH) * (a2 - 1.0) + 1.0;
	return a2 / (PI * f * f);
}

float3 BRDF_lambertian(float3 f0, float3 f90, float3 diffuseColor, float specularWeight, float VdotH) {
	return (1.0 - specularWeight * F_Schlick(f0, f90, VdotH)) * (diffuseColor / PI);
}

float3 BRDF_specularGGX(float3 f0, float3 f90, float alphaRoughness, float specularWeight, float VdotH, float NdotL, float NdotV, float NdotH) {
	float3 F = F_Schlick(f0, f90, VdotH);
	float Vis = V_GGX(NdotL, NdotV, alphaRoughness);
	float D = D_GGX(NdotH, alphaRoughness);
	return specularWeight * F * Vis * D;
}

float3 pbr(float3 worldSpacePos, float3 v, float3 n, float3 albedo, float metallic, float roughness, float ao) {
	float3 f0 = float3(0.04, 0.04, 0.04) + (albedo - float3(0.04, 0.04, 0.04)) * metallic;
	float3 f90 = float3(1.0, 1.0, 1.0);
	float specularWeight = 1.0;
	float3 f_specular = float3(0.0, 0.0, 0.0);
	float3 f_diffuse = float3(0.0, 0.0, 0.0);
	float3 c_diff = albedo * (1.0 - metallic);

	for (int i = 0; i < 4; ++i) {
		float4 lcol = lights[i][1];
		if (lcol.r + lcol.g + lcol.b > 0.0) {
			float4 ldir = lights[i][0];
			float4 lpos = lights[i][2];
			float4 lmore = lights[i][3];
			int type = int(lmore.y + 0.5);
			float3 pointToLight;
			if (type == 0) pointToLight = -ldir.xyz;
			else pointToLight = lpos.xyz - worldSpacePos;
			float3 l = normalize(pointToLight);
			float3 h = normalize(l + v);
			float NdotL = clampedDot(n, l);
			float NdotV = clampedDot(n, v);
			float NdotH = clampedDot(n, h);
			float VdotH = clampedDot(v, h);
			if (NdotL > 0.0 || NdotV > 0.0) {
				float3 intensity = getLighIntensity(i, pointToLight);
				f_diffuse += intensity * NdotL * BRDF_lambertian(f0, f90, c_diff, specularWeight, VdotH);
				f_specular += intensity * NdotL * BRDF_specularGGX(f0, f90, roughness * roughness, specularWeight, VdotH, NdotL, NdotV, NdotH);
			}
		}
	}
	// Image-based lighting is not implemented yet (no cube maps in D3D11).
	return f_diffuse + f_specular;
}

float3 rgb2hsv(float3 c) {
	float4 K = float4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
	float4 p = lerp(float4(c.b, c.g, K.w, K.z), float4(c.g, c.b, K.x, K.y), step(c.b, c.g));
	float4 q = lerp(float4(p.x, p.y, p.w, c.r), float4(c.r, p.y, p.z, p.x), step(p.x, c.r));
	float d = q.x - min(q.w, q.y);
	float e = 1.0e-10;
	return float3(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}

float3 hsv2rgb(float3 c) {
	float4 K = float4(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
	float3 p = abs(frac(c.xxx + K.xyz) * 6.0 - K.www);
	return c.z * lerp(K.xxx, clamp(p - K.xxx, 0.0, 1.0), c.y);
}

float3 hue_shift(float3 color, float dhue) {
	float3 colorhsv = rgb2hsv(color);
	colorhsv.x = colorhsv.x + dhue - floor(colorhsv.x + dhue);
	return hsv2rgb(colorhsv);
}

float3 getNormal(VSOut pin, bool isFront) {
	float2 uv_dx = ddx(pin.texcoord);
	float2 uv_dy = ddy(pin.texcoord);
	if (length(uv_dx) <= 1e-2) uv_dx = float2(1.0, 0.0);
	if (length(uv_dy) <= 1e-2) uv_dy = float2(0.0, 1.0);
	float3 t_ = (uv_dy.y * ddx(pin.worldSpacePos) - uv_dx.y * ddy(pin.worldSpacePos)) /
		(uv_dx.x * uv_dy.y - uv_dy.x * uv_dx.y);
	float3 n = pin.normal;
	float3 tg = pin.tangent;
	float3 bg = pin.bitangent;
	if (n.x + n.y + n.z != 0.0) {
		if (tg.x + tg.y + tg.z != 0.0) {
			tg = normalize(tg);
			bg = normalize(bg);
			n = normalize(n);
		} else {
			n = normalize(n);
			tg = normalize(t_ - n * dot(n, t_));
			bg = cross(n, tg);
		}
	} else {
		n = normalize(cross(ddx(pin.worldSpacePos), ddy(pin.worldSpacePos)));
		tg = normalize(t_ - n * dot(n, t_));
		bg = cross(n, tg);
	}
	if (!isFront) {
		tg = -tg;
		bg = -bg;
		n = -n;
	}
	if (flags.y != 0.0) {
		float3 nm = normalMap.Sample(samp, mul(normalMapTransform, float4(pin.texcoord, 1.0, 0.0)).xy).xyz * 2.0 - 1.0;
		return normalize(mul(nm, float3x3(tg, bg, n)));
	}
	return n;
}

float4 PSMain(VSOut pin, bool isFront : SV_IsFrontFace) : SV_TARGET {
	if (envParams.w > 0.5) {
		return float4(1.0, 0.0, 1.0, 1.0); // IKEMEN_MODEL_DEBUG: coverage test
	}
	float4 FragColor = float4(1.0, 1.0, 1.0, 1.0);
	if (flags.x != 0.0) {
		FragColor = tex.Sample(samp, mul(texTransform, float4(pin.texcoord, 1.0, 0.0)).xy);
		FragColor.rgb = pow(FragColor.rgb, 2.2);
	}
	FragColor *= baseColorFactor;
	FragColor *= pin.vColor;
	float meshOutline = cameraPosition.w;
	if (meshOutline > 0.0) {
		FragColor.rgb = float3(0.0, 0.0, 0.0);
	} else if (flags2.x == 0.0) { // not unlit
		float3 normalF = pin.normal;
		if (flags.y != 0.0) {
			normalF = getNormal(pin, isFront);
		}
		float2 mr = misc.xy;
		if (flags.z != 0.0) {
			mr = metallicRoughnessMap.Sample(samp, mul(metallicRoughnessMapTransform, float4(pin.texcoord, 1.0, 0.0)).xy).bg;
		}
		float ao = 1.0;
		float aoStrength = flags2.w;
		if (aoStrength > 0.0) {
			ao = 1.0 + aoStrength * (ambientOcclusionMap.Sample(samp, mul(ambientOcclusionMapTransform, float4(pin.texcoord, 1.0, 0.0)).xy).r - 1.0);
		}
		FragColor.rgb = pbr(pin.worldSpacePos, normalize(cameraPosition.xyz - pin.worldSpacePos), normalize(normalF),
			FragColor.rgb, mr.x, mr.y, ao);
		if (flags.w != 0.0) {
			FragColor.rgb += emission.rgb * pow(emissionMap.Sample(samp, mul(emissionMapTransform, float4(pin.texcoord, 1.0, 0.0)).xy).rgb, 2.2);
		} else {
			FragColor.rgb += emission.rgb;
		}
	}
	FragColor.rgb *= FragColor.a;

	if (flags2.y == 0.0) { // alpha cutout
		if (FragColor.a < flags2.z) discard;
		FragColor.a = 1.0;
	} else if (FragColor.a <= 0.0) {
		discard;
	}

	float3 c_straight = pow(FragColor.rgb, 1.0 / 2.2);
	float alpha = FragColor.a;
	if (alpha > 0.0) {
		c_straight /= alpha;
		c_straight = clamp(c_straight, 0.0, 1.0);
	}
	if (frameParams.y != 0.0) c_straight = hue_shift(c_straight, frameParams.y);
	if (frameParams.z != 0.0) c_straight = float3(1.0, 1.0, 1.0) - c_straight;
	float3 desat = float3((c_straight.r + c_straight.g + c_straight.b) / 3.0, (c_straight.r + c_straight.g + c_straight.b) / 3.0, (c_straight.r + c_straight.g + c_straight.b) / 3.0);
	c_straight = lerp(c_straight, desat, frameParams.x) + addColor.rgb;
	c_straight *= multColor.rgb;
	c_straight = clamp(c_straight, 0.0, 1.0);
	FragColor.rgb = c_straight * alpha;
	return FragColor;
}
`

// d3dModelCB mirrors the HLSL ModelCB layout. Every member is a float4
// (matrices are four float4 rows as uploaded column-major), so the Go
// layout matches the cbuffer packing exactly.
type d3dModelCB struct {
	Model                         [16]float32
	View                          [16]float32
	Projection                    [16]float32
	NormalMatrix                  [16]float32
	LightMatrices                 [4][16]float32
	CameraPos                     [4]float32
	FrameParams                   [4]float32
	AddColor                      [4]float32
	MultColor                     [4]float32
	Counts                        [4]float32
	MorphWeights                  [2][4]float32
	MorphOffset                   [4]float32
	Flags                         [4]float32
	Flags2                        [4]float32
	BaseColor                     [4]float32
	Emission                      [4]float32
	Misc                          [4]float32
	TexTransform                  [16]float32
	NormalMapTransform            [16]float32
	MetallicRoughnessMapTransform [16]float32
	AmbientOcclusionMapTransform  [16]float32
	EmissionMapTransform          [16]float32
	Lights                        [4][4][4]float32
	EnvRotation                   [16]float32
	EnvParams                     [4]float32
}

// d3dModelVertex matches the input layout below (144 bytes per vertex).
type d3dModelVertex struct {
	Pos      [3]float32
	UV       [2]float32
	Normal   [3]float32
	Tangent  [4]float32
	Color    [4]float32
	Joints0  [4]float32
	Weights0 [4]float32
	Joints1  [4]float32
	Weights1 [4]float32
	Outline  [4]float32
}

// 3D model rendering in D3D11 is experimental (skinning/IBL incomplete):
// opt-in only. Without IKEMEN_D3D11_MODELS=1 the backend behaves exactly like
// before the model pipeline was added (2D only, IsModelEnabled() == false).
var d3d11ModelsEnabled = os.Getenv("IKEMEN_D3D11_MODELS") != ""

func (r *Renderer_D3D11) initModelPipeline() {
	if !d3d11ModelsEnabled {
		LogMessage("[D3D11] 3D models disabled (experimental: set IKEMEN_D3D11_MODELS=1 to enable)")
		return
	}
	var vsBytes, psBytes []byte
	var err error
	for _, ver := range []string{"5_0", "4_0"} {
		if vsBytes, err = d3dCompileHLSL([]byte(d3d11ModelHLSL), "VSMain", "vs_"+ver); err != nil {
			continue
		}
		if psBytes, err = d3dCompileHLSL([]byte(d3d11ModelHLSL), "PSMain", "ps_"+ver); err != nil {
			continue
		}
		break
	}
	if err != nil || vsBytes == nil || psBytes == nil {
		LogMessage("[D3D11] Model shader compile failed, 3D models disabled: %v", err)
		return
	}
	var vsObj, psObj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateVertexShader, uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))), 0, uintptr(unsafe.Pointer(&vsObj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] model CreateVertexShader failed (hr=0x%08x)", uint32(hr))
		return
	}
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreatePixelShader, uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&psBytes[0])), uintptr(uint32(len(psBytes))), 0, uintptr(unsafe.Pointer(&psObj)))
	if !hrOK(hr) {
		d3dRelease(unsafe.Pointer(vsObj))
		LogMessage("[D3D11] model CreatePixelShader failed (hr=0x%08x)", uint32(hr))
		return
	}
	r.modelVS = unsafe.Pointer(vsObj)
	r.modelPS = unsafe.Pointer(psObj)

	name := func(s string) *byte { p, _ := BytePtrFromString(s); return p }
	// DXGI formats: R32G32B32A32_FLOAT=2, R32G32B32_FLOAT=6, R32G32_FLOAT=16.
	elems := []d3dInputElementDesc{
		{SemanticName: name("POSITION"), Format: 6, AlignedByteOffset: 0},
		{SemanticName: name("TEXCOORD"), SemanticIndex: 0, Format: 16, AlignedByteOffset: 12},
		{SemanticName: name("NORMAL"), Format: 6, AlignedByteOffset: 20},
		{SemanticName: name("TANGENT"), Format: 2, AlignedByteOffset: 32},
		{SemanticName: name("COLOR"), SemanticIndex: 0, Format: 2, AlignedByteOffset: 48},
		{SemanticName: name("BLENDINDICES"), SemanticIndex: 0, Format: 2, AlignedByteOffset: 64},
		{SemanticName: name("BLENDWEIGHT"), SemanticIndex: 0, Format: 2, AlignedByteOffset: 80},
		{SemanticName: name("BLENDINDICES"), SemanticIndex: 1, Format: 2, AlignedByteOffset: 96},
		{SemanticName: name("BLENDWEIGHT"), SemanticIndex: 1, Format: 2, AlignedByteOffset: 112},
		{SemanticName: name("TEXCOORD"), SemanticIndex: 1, Format: 2, AlignedByteOffset: 128},
	}
	var layoutObj *d3dObject
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateInputLayout, uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&elems[0])), uintptr(len(elems)),
		uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))),
		uintptr(unsafe.Pointer(&layoutObj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] model CreateInputLayout failed (hr=0x%08x)", uint32(hr))
		r.releaseModelPipeline()
		return
	}
	r.modelLayout = unsafe.Pointer(layoutObj)
	r.modelCB = r.createBuffer(uint32(unsafe.Sizeof(d3dModelCB{})), d3dUsageDynamic, d3dBindConstantBuffer, d3dCPUAccessWrite)
	if r.modelCB == nil {
		r.releaseModelPipeline()
		return
	}

	// Depth stencil states: sprites (off), models (test+write), outlines/blend (test, no write).
	newDSS := func(depthEnable, writeMask uint32) unsafe.Pointer {
		desc := d3dDepthStencilDesc{
			DepthEnable: depthEnable, DepthWriteMask: writeMask, DepthFunc: 2, // LESS
		}
		var obj *d3dObject
		hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateDepthStencilState, uintptr(unsafe.Pointer(r.dev)),
			uintptr(unsafe.Pointer(&desc)), uintptr(unsafe.Pointer(&obj)))
		if !hrOK(hr) {
			return nil
		}
		return unsafe.Pointer(obj)
	}
	r.dssOff = newDSS(0, 0)
	r.dssOnWrite = newDSS(1, 1)
	r.dssOnNoWrite = newDSS(1, 0)

	newRaster := func(cullMode, frontCCW uint32) unsafe.Pointer {
		desc := d3dRasterizerDesc{
			FillMode: 3, CullMode: cullMode, FrontCounterClockwise: frontCCW,
			DepthClipEnable: 1, MultisampleEnable: 0,
		}
		var obj *d3dObject
		hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateRasterizerState, uintptr(unsafe.Pointer(r.dev)),
			uintptr(unsafe.Pointer(&desc)), uintptr(unsafe.Pointer(&obj)))
		if !hrOK(hr) {
			return nil
		}
		return unsafe.Pointer(obj)
	}
	// D3D11_CULL_MODE: NONE=1, FRONT=2, BACK=3.
	// D3D's viewport flips Y relative to GL, so a triangle that is
	// counter-clockwise in GL clip space is clockwise in D3D screen space:
	// GL's default CCW front maps to FrontCounterClockwise = 0.
	r.rastCullNone = newRaster(1, 0)   // CULL_NONE
	r.rastCullBackCC = newRaster(3, 0) // CULL_BACK, GL CCW front (D3D CW)
	r.rastCullBackCW = newRaster(3, 1) // CULL_BACK, GL CW front (inverted winding)

	r.modelReady = true
	LogMessage("[D3D11] 3D model pipeline enabled (no shadows/IBL yet)")
}

func (r *Renderer_D3D11) releaseModelPipeline() {
	for i := range r.modelVB {
		d3dRelease(r.modelVB[i])
		r.modelVB[i] = nil
		r.modelVBCap[i] = 0
		r.modelVBData[i] = nil
		d3dRelease(r.modelIB[i])
		r.modelIB[i] = nil
		r.modelIBCap[i] = 0
	}
	for _, vb := range r.modelPackCache {
		d3dRelease(vb)
	}
	r.modelPackCache = nil
	r.modelCurrentVB = nil
	d3dRelease(r.modelPackedVB)
	r.modelPackedVB = nil
	r.modelPackedCap = 0
	d3dRelease(r.modelDSV)
	r.modelDSV = nil
	d3dRelease(r.modelDepthTex)
	r.modelDepthTex = nil
	if !r.modelReady {
		// Still release whatever was partially created if init failed early.
		d3dRelease(r.modelLayout)
		d3dRelease(r.modelVS)
		d3dRelease(r.modelPS)
		d3dRelease(r.modelCB)
		d3dRelease(r.dssOff)
		d3dRelease(r.dssOnWrite)
		d3dRelease(r.dssOnNoWrite)
		d3dRelease(r.rastCullNone)
		d3dRelease(r.rastCullBackCC)
		d3dRelease(r.rastCullBackCW)
		r.modelLayout, r.modelVS, r.modelPS, r.modelCB = nil, nil, nil, nil
		r.dssOff, r.dssOnWrite, r.dssOnNoWrite = nil, nil, nil
		r.rastCullNone, r.rastCullBackCC, r.rastCullBackCW = nil, nil, nil
	}
	r.modelReady = false
}

// createModelDepth (re)creates the depth-stencil target attached to the
// internal render target. Models are depth tested; sprites never are.
func (r *Renderer_D3D11) createModelDepth(width, height int32) {
	// Without the model pipeline there is no depth-stencil state to disable
	// depth testing for the 2D sprites, so never attach a depth buffer.
	if !r.modelReady {
		return
	}
	d3dRelease(r.modelDSV)
	r.modelDSV = nil
	d3dRelease(r.modelDepthTex)
	r.modelDepthTex = nil
	r.modelDepthW, r.modelDepthH = 0, 0
	if width <= 0 || height <= 0 || r.dev == nil {
		return
	}
	desc := d3dTexture2DDesc{
		Width: uint32(width), Height: uint32(height), MipLevels: 1, ArraySize: 1,
		Format: dxgiFormatD32Float, SampleDesc: dxgiSampleDesc{Count: 1},
		Usage: d3dUsageDefault, BindFlags: d3dBindDepthStencil,
	}
	var texObj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateTexture2D, uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)), 0, uintptr(unsafe.Pointer(&texObj)))
	if !hrOK(hr) || texObj == nil {
		LogMessage("[D3D11] model depth CreateTexture2D failed (hr=0x%08x)", uint32(hr))
		return
	}
	var dsvObj *d3dObject
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateDepthStencilView, uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(texObj)), 0, uintptr(unsafe.Pointer(&dsvObj)))
	if !hrOK(hr) || dsvObj == nil {
		d3dRelease(unsafe.Pointer(texObj))
		LogMessage("[D3D11] CreateDepthStencilView failed (hr=0x%08x)", uint32(hr))
		return
	}
	r.modelDepthTex = unsafe.Pointer(texObj)
	r.modelDSV = unsafe.Pointer(dsvObj)
	r.modelDepthW, r.modelDepthH = width, height
}

// --- Model pipeline interface -------------------------------------------

func (r *Renderer_D3D11) prepareModelPipeline(bufferIndex uint32, env *Environment) {
	if !r.modelReady {
		return
	}
	r.modelActiveBuf = bufferIndex
	r.modelInPass = true
	if r.modelDSV != nil && r.modelDepthW == r.rtW && r.modelDepthH == r.rtH {
		r.clearModelDepth()
	}
	// The depth buffer is attached to the render target for the whole frame;
	// make sure it matches the current internal resolution.
	if r.modelDSV == nil || r.modelDepthW != r.rtW || r.modelDepthH != r.rtH {
		r.createModelDepth(r.rtW, r.rtH)
		if r.modelDSV != nil {
			var rtDSV uintptr = uintptr(r.modelDSV)
			syscall.SyscallN(r.ctx.Vtbl.OMSetRenderTargets, r.ctxPtr(), 1, uintptr(unsafe.Pointer(&r.rtRTV)), rtDSV)
			r.clearModelDepth()
			r.invalidateBindings()
		}
	}
}

func (r *Renderer_D3D11) SetModelPipeline(eq BlendEquation, src, dst BlendFunc, depthTest, depthMask, doubleSided, invertFrontFace,
	useUV, useNormal, useTangent, useVertColor, useJoint0, useJoint1, useOutlineAttribute bool, numVertices, vertAttrOffset uint32) {
	if !r.modelReady {
		return
	}
	r.modelInPass = true
	// States.
	r.EnableBlending(eq, src, dst)
	if depthTest {
		if depthMask {
			r.modelDSS = r.dssOnWrite
		} else {
			r.modelDSS = r.dssOnNoWrite
		}
	} else {
		r.modelDSS = r.dssOff
	}
	// GL front face default is CCW; D3D's FrontCounterClockwise=true matches it.
	// invertFrontFace swaps the winding (reverseCull is passed here).
	if doubleSided {
		r.modelRaster = r.rastCullNone
	} else if invertFrontFace {
		r.modelRaster = r.rastCullBackCW
	} else {
		r.modelRaster = r.rastCullBackCC
	}
	r.buildModelVertexBuffer(numVertices, vertAttrOffset, useUV, useNormal, useTangent, useVertColor, useJoint0, useJoint1, useOutlineAttribute)
}

func (r *Renderer_D3D11) SetMeshOutlinePipeline(invertFrontFace bool, meshOutline float32) {
	if !r.modelReady {
		return
	}
	if invertFrontFace {
		r.modelRaster = r.rastCullBackCW
	} else {
		r.modelRaster = r.rastCullBackCC
	}
	r.modelDSS = r.dssOnWrite
	r.modelCBData.CameraPos[3] = meshOutline
	r.modelCBDirty = true
}

func (r *Renderer_D3D11) ReleaseModelPipeline() {}

func (r *Renderer_D3D11) SetModelUniformI(name string, val int) {
	cb := &r.modelCBData
	switch name {
	case "numJoints":
		cb.Counts[0] = float32(val)
	case "numTargets":
		cb.Counts[1] = float32(val)
	case "morphTargetTextureDimension":
		cb.Counts[2] = float32(val)
	case "numVertices":
		cb.Counts[3] = float32(val)
	case "useTexture":
		cb.Flags[0] = float32(val)
	case "useNormalMap":
		cb.Flags[1] = float32(val)
	case "useMetallicRoughnessMap":
		cb.Flags[2] = float32(val)
	case "useEmissionMap":
		cb.Flags[3] = float32(val)
	case "unlit":
		cb.Flags2[0] = float32(val)
	case "enableAlpha":
		cb.Flags2[1] = float32(val)
	case "neg":
		cb.FrameParams[2] = float32(val)
	default:
		return
	}
	r.modelCBDirty = true
}

func (r *Renderer_D3D11) SetModelUniformF(name string, values ...float32) {
	cb := &r.modelCBData
	switch name {
	case "cameraPosition":
		if len(values) >= 3 {
			cb.CameraPos[0], cb.CameraPos[1], cb.CameraPos[2] = values[0], values[1], values[2]
		} else {
			return
		}
	case "metallicRoughness":
		if len(values) >= 2 {
			cb.Misc[0], cb.Misc[1] = values[0], values[1]
		} else {
			return
		}
	case "ambientOcclusionStrength":
		if len(values) >= 1 {
			cb.Flags2[3] = values[0]
		} else {
			return
		}
	case "alphaThreshold":
		if len(values) >= 1 {
			cb.Flags2[2] = values[0]
		} else {
			return
		}
	case "emission":
		if len(values) >= 3 {
			cb.Emission[0], cb.Emission[1], cb.Emission[2] = values[0], values[1], values[2]
		} else {
			return
		}
	case "hue":
		if len(values) >= 1 {
			cb.FrameParams[1] = values[0]
		} else {
			return
		}
	case "gray":
		if len(values) >= 1 {
			cb.FrameParams[0] = values[0]
		} else {
			return
		}
	case "meshOutline":
		if len(values) >= 1 {
			cb.CameraPos[3] = values[0]
		} else {
			return
		}
	case "environmentIntensity":
		if len(values) >= 1 {
			cb.EnvParams[0] = values[0]
		} else {
			return
		}
	default:
		if len(name) > 0 && len(values) > 0 && name[0] == 'l' {
			if fi, field, ok := parseModelLight(name); ok && fi >= 0 && fi < 4 {
				switch field {
				case "color":
					copy(cb.Lights[fi][1][:3], values)
				case "direction":
					copy(cb.Lights[fi][0][:3], values)
				case "position":
					copy(cb.Lights[fi][2][:3], values)
				case "range":
					cb.Lights[fi][0][3] = values[0]
				case "intensity":
					cb.Lights[fi][1][3] = values[0]
				case "innerConeCos":
					cb.Lights[fi][2][3] = values[0]
				case "outerConeCos":
					cb.Lights[fi][3][0] = values[0]
				case "type":
					cb.Lights[fi][3][1] = values[0]
				case "shadowBias":
					cb.Lights[fi][3][2] = values[0]
				case "shadowMapFar":
					cb.Lights[fi][3][3] = values[0]
				default:
					return
				}
				r.modelCBDirty = true
			}
		}
		return
	}
	r.modelCBDirty = true
}

// parseModelLight parses names like "lights[2].color".
func parseModelLight(name string) (int, string, bool) {
	const prefix = "lights["
	if len(name) <= len(prefix) || name[:len(prefix)] != prefix {
		return 0, "", false
	}
	rest := name[len(prefix):]
	idx := 0
	ok := false
	for i := 0; i < len(rest) && rest[i] >= '0' && rest[i] <= '9'; i++ {
		idx = idx*10 + int(rest[i]-'0')
		ok = true
	}
	if !ok || idx >= 4 {
		return 0, "", false
	}
	for i := 0; i < len(rest); i++ {
		if rest[i] == ']' {
			if i+2 < len(rest) && rest[i+1] == '.' {
				return idx, rest[i+2:], true
			}
			return 0, "", false
		}
	}
	return 0, "", false
}

func (r *Renderer_D3D11) SetModelUniformFv(name string, values []float32) {
	cb := &r.modelCBData
	switch name {
	case "add":
		copy(cb.AddColor[:], values)
	case "mult":
		copy(cb.MultColor[:], values)
	case "baseColorFactor":
		copy(cb.BaseColor[:], values)
	case "emission":
		copy(cb.Emission[:], values)
	case "morphTargetWeight":
		if len(values) >= 4 {
			copy(cb.MorphWeights[0][:], values[:4])
		}
		if len(values) >= 8 {
			copy(cb.MorphWeights[1][:], values[4:8])
		}
	case "morphTargetOffset":
		copy(cb.MorphOffset[:], values)
	default:
		return
	}
	r.modelCBDirty = true
}

func (r *Renderer_D3D11) SetModelUniformMatrix(name string, value []float32) {
	if len(value) < 16 {
		return
	}
	cb := &r.modelCBData
	switch name {
	case "model":
		copy(cb.Model[:], value[:16])
	case "view":
		copy(cb.View[:], value[:16])
	case "projection":
		copy(cb.Projection[:], value[:16])
	case "normalMatrix":
		copy(cb.NormalMatrix[:], value[:16])
	case "lightMatrices[0]":
		copy(cb.LightMatrices[0][:], value[:16])
	case "lightMatrices[1]":
		copy(cb.LightMatrices[1][:], value[:16])
	case "lightMatrices[2]":
		copy(cb.LightMatrices[2][:], value[:16])
	case "lightMatrices[3]":
		copy(cb.LightMatrices[3][:], value[:16])
	default:
		return
	}
	r.modelCBDirty = true
}

// expandMat3 pads a column-major 3x3 matrix to the float4x4 cbuffer slot.
func expandMat3(m []float32) [16]float32 {
	var out [16]float32
	for c := 0; c < 3; c++ {
		out[c*4+0] = m[c*3+0]
		out[c*4+1] = m[c*3+1]
		out[c*4+2] = m[c*3+2]
	}
	out[15] = 1
	return out
}

func (r *Renderer_D3D11) SetModelUniformMatrix3(name string, value []float32) {
	if len(value) < 9 {
		return
	}
	cb := &r.modelCBData
	switch name {
	case "texTransform":
		cb.TexTransform = expandMat3(value)
	case "normalMapTransform":
		cb.NormalMapTransform = expandMat3(value)
	case "metallicRoughnessMapTransform":
		cb.MetallicRoughnessMapTransform = expandMat3(value)
	case "ambientOcclusionMapTransform":
		cb.AmbientOcclusionMapTransform = expandMat3(value)
	case "emissionMapTransform":
		cb.EmissionMapTransform = expandMat3(value)
	default:
		return
	}
	r.modelCBDirty = true
}

func (r *Renderer_D3D11) SetModelTexture(name string, t Texture) {
	dt, _ := t.(*Texture_D3D11)
	switch name {
	case "jointMatrices":
		r.modelTexVS[0] = dt
	case "morphTargetValues":
		r.modelTexVS[1] = dt
	case "tex":
		r.modelTexPS[0] = dt
	case "normalMap":
		r.modelTexPS[1] = dt
	case "metallicRoughnessMap":
		r.modelTexPS[2] = dt
	case "ambientOcclusionMap":
		r.modelTexPS[3] = dt
	case "emissionMap":
		r.modelTexPS[4] = dt
	}
}

// --- Model buffers ------------------------------------------------------

func (r *Renderer_D3D11) SetModelVertexData(bufferIndex uint32, values []byte) {
	if bufferIndex >= 2 {
		return
	}
	// New model geometry: drop the packed vertex-buffer cache.
	for _, vb := range r.modelPackCache {
		d3dRelease(vb)
	}
	r.modelPackCache = make(map[d3dModelPackKey]unsafe.Pointer)
	r.modelCurrentVB = nil
	r.modelVBData[bufferIndex] = values
	need := len(values)
	if need == 0 {
		return
	}
	if r.modelVB[bufferIndex] == nil || r.modelVBCap[bufferIndex] < need {
		d3dRelease(r.modelVB[bufferIndex])
		r.modelVB[bufferIndex] = r.createBuffer(uint32(need), d3dUsageDefault, d3dBindVertexBuffer, 0)
		r.modelVBCap[bufferIndex] = need
	}
	if r.modelVB[bufferIndex] == nil || r.modelVBCap[bufferIndex] < need {
		return
	}
	box := d3dBox{Right: uint32(need), Bottom: 1, Back: 1}
	syscall.SyscallN(r.ctx.Vtbl.UpdateSubresource, r.ctxPtr(), uintptr(r.modelVB[bufferIndex]), 0,
		uintptr(unsafe.Pointer(&box)), uintptr(unsafe.Pointer(&values[0])), 0, 0)
}

func (r *Renderer_D3D11) SetModelIndexData(bufferIndex uint32, values ...uint32) {
	if bufferIndex >= 2 || len(values) == 0 {
		return
	}
	need := len(values) * 4
	if r.modelIB[bufferIndex] == nil || r.modelIBCap[bufferIndex] < need {
		d3dRelease(r.modelIB[bufferIndex])
		r.modelIB[bufferIndex] = r.createBuffer(uint32(need), d3dUsageDefault, d3dBindIndexBuffer, 0)
		r.modelIBCap[bufferIndex] = need
	}
	if r.modelIB[bufferIndex] == nil {
		return
	}
	box := d3dBox{Right: uint32(need), Bottom: 1, Back: 1}
	syscall.SyscallN(r.ctx.Vtbl.UpdateSubresource, r.ctxPtr(), uintptr(r.modelIB[bufferIndex]), 0,
		uintptr(unsafe.Pointer(&box)), uintptr(unsafe.Pointer(&values[0])), 0, 0)
}

// buildModelVertexBuffer repacks the current primitive's SoA vertex arrays
// into the interleaved dynamic vertex buffer expected by the input layout.
type d3dModelPackKey struct {
	buf    uint32
	offset uint32
	verts  uint32
	flags  uint32
}

// buildModelVertexBuffer returns (and caches) an interleaved vertex buffer
// for the current primitive. The primitive's SoA blob never changes after
// load, so the pack+upload happens once per primitive instead of per draw.
func (r *Renderer_D3D11) buildModelVertexBuffer(numVertices, vertAttrOffset uint32, useUV, useNormal, useTangent, useVertColor, useJoint0, useJoint1, useOutlineAttribute bool) {
	r.modelCurrentVB = nil
	if numVertices == 0 || r.modelActiveBuf >= 2 {
		return
	}
	var fl uint32
	if useUV {
		fl |= 1 << 0
	}
	if useNormal {
		fl |= 1 << 1
	}
	if useTangent {
		fl |= 1 << 2
	}
	if useVertColor {
		fl |= 1 << 3
	}
	if useJoint0 {
		fl |= 1 << 4
	}
	if useJoint1 {
		fl |= 1 << 5
	}
	if useOutlineAttribute {
		fl |= 1 << 6
	}
	key := d3dModelPackKey{buf: r.modelActiveBuf, offset: vertAttrOffset, verts: numVertices, flags: fl}
	if r.modelPackCache == nil {
		r.modelPackCache = make(map[d3dModelPackKey]unsafe.Pointer)
	}
	if vb, ok := r.modelPackCache[key]; ok {
		r.modelCurrentVB = vb
		return
	}
	data := r.modelVBData[r.modelActiveBuf]
	n := int(numVertices)
	need := n * int(unsafe.Sizeof(d3dModelVertex{}))
	if len(data) == 0 || int(vertAttrOffset) >= len(data) {
		return
	}
	out := make([]d3dModelVertex, n)
	// Offsets are in bytes from vertAttrOffset; each array is [comps][n].
	base := int(vertAttrOffset)
	step := func(comps int) int {
		c := base
		base += comps * n * 4
		return c
	}
	// SoA array at byte offset off: component c of vertex i is at off+(i+c*n)*4.
	pull := func(off, i, comps int) (dst [4]float32) {
		for c := 0; c < comps; c++ {
			dst[c] = *(*float32)(unsafe.Pointer(&data[off+(i+c*n)*4]))
		}
		return
	}
	offID := step(1) // vertexId is not consumed: SV_VertexID is used
	offPos := step(3)
	offUV := 0
	if useUV {
		offUV = step(2)
	}
	offNormal := 0
	if useNormal {
		offNormal = step(3)
	}
	offTan := 0
	if useTangent {
		offTan = step(4)
	}
	offCol := 0
	if useVertColor {
		offCol = step(4)
	}
	offJ0, offW0, offJ1, offW1 := 0, 0, 0, 0
	if useJoint0 {
		offJ0 = step(4)
		offW0 = step(4)
		if useJoint1 {
			offJ1 = step(4)
			offW1 = step(4)
		}
	}
	offOut := 0
	if useOutlineAttribute {
		offOut = step(4)
	}
	_ = offID
	for i := 0; i < n; i++ {
		v := &out[i]
		p := pull(offPos, i, 3)
		v.Pos = [3]float32{p[0], p[1], p[2]}
		if useUV {
			p = pull(offUV, i, 2)
			v.UV = [2]float32{p[0], p[1]}
		}
		if useNormal {
			p = pull(offNormal, i, 3)
			v.Normal = [3]float32{p[0], p[1], p[2]}
		}
		if useTangent {
			v.Tangent = pull(offTan, i, 4)
		}
		if useVertColor {
			v.Color = pull(offCol, i, 4)
		} else {
			v.Color = [4]float32{1, 1, 1, 1}
		}
		if useJoint0 {
			v.Joints0 = pull(offJ0, i, 4)
			v.Weights0 = pull(offW0, i, 4)
			if useJoint1 {
				v.Joints1 = pull(offJ1, i, 4)
				v.Weights1 = pull(offW1, i, 4)
			}
		}
		if useOutlineAttribute {
			v.Outline = pull(offOut, i, 4)
		}
	}
	if !r.modelPackLogged && n > 0 {
		r.modelPackLogged = true
		r.modelFirstPos = out[0].Pos
		LogMessage("[D3D11] model pack: dataLen=%d off=%d n=%d v0.pos=(%.3f,%.3f,%.3f) v0.uv=(%.3f,%.3f) flags=(uv=%v nrm=%v tan=%v col=%v j0=%v j1=%v out=%v)",
			len(data), vertAttrOffset, n, out[0].Pos[0], out[0].Pos[1], out[0].Pos[2],
			out[0].UV[0], out[0].UV[1],
			useUV, useNormal, useTangent, useVertColor, useJoint0, useJoint1, useOutlineAttribute)
	}
	vb := r.createBuffer(uint32(need), d3dUsageDefault, d3dBindVertexBuffer, 0)
	if vb == nil {
		return
	}
	box := d3dBox{Right: uint32(need), Bottom: 1, Back: 1}
	syscall.SyscallN(r.ctx.Vtbl.UpdateSubresource, r.ctxPtr(), uintptr(vb), 0,
		uintptr(unsafe.Pointer(&box)), uintptr(unsafe.Pointer(&out[0])), 0, 0)
	r.modelPackCache[key] = vb
	r.modelCurrentVB = vb
}
func (r *Renderer_D3D11) uploadModelCB() {
	if !r.modelCBDirty || r.modelCB == nil {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.modelCB), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if !hrOK(hr) || mapped.PData == 0 {
		return
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), int(unsafe.Sizeof(r.modelCBData)))
	copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&r.modelCBData)), int(unsafe.Sizeof(r.modelCBData))))
	syscall.SyscallN(r.ctx.Vtbl.Unmap, r.ctxPtr(), uintptr(r.modelCB), 0)
	r.modelCBDirty = false
}

func (r *Renderer_D3D11) drawModelElements(mode PrimitiveMode, count, offset int) {
	if !r.modelReady || count <= 0 || r.modelActiveBuf >= 2 {
		return
	}
	t0 := time.Now()
	defer func() {
		r.modelDrawNanos += time.Since(t0).Nanoseconds()
		r.modelDrawCalls++
	}()
	ib := r.modelIB[r.modelActiveBuf]
	vb := r.modelCurrentVB
	if ib == nil || vb == nil {
		return
	}
	ctx := r.ctxPtr()
	if d3dModelDebugCoverage {
		r.modelCBData.EnvParams[3] = 1
	}
	r.uploadModelCB()

	mb := &r.modelBound
	// Pipeline (shaders, layout, CB): set once until the sprite pipeline binds.
	if !mb.valid {
		mb.vsTex = [2]unsafe.Pointer{}
		mb.vsSamp = [2]unsafe.Pointer{}
		mb.psTex = [5]unsafe.Pointer{}
		mb.psSamp = [5]unsafe.Pointer{}
		mb.raster, mb.dss, mb.blend = nil, nil, nil
		mb.vb, mb.ib = nil, nil
		mb.topology = 0
		syscall.SyscallN(r.ctx.Vtbl.VSSetShader, ctx, uintptr(r.modelVS), 0, 0)
		syscall.SyscallN(r.ctx.Vtbl.PSSetShader, ctx, uintptr(r.modelPS), 0, 0)
		syscall.SyscallN(r.ctx.Vtbl.IASetInputLayout, ctx, uintptr(r.modelLayout))
		syscall.SyscallN(r.ctx.Vtbl.VSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.modelCB)))
		syscall.SyscallN(r.ctx.Vtbl.PSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.modelCB)))
		mb.valid = true
	}

	// Rasterizer / depth / blend (only when they change).
	raster := r.modelRaster
	dss := r.modelDSS
	if d3dModelDebugNoCull {
		raster = r.rastCullNone
	}
	if d3dModelDebugNoDepth {
		dss = r.dssOff
	}
	if raster != nil && mb.raster != raster {
		syscall.SyscallN(r.ctx.Vtbl.RSSetState, ctx, uintptr(raster))
		mb.raster = raster
	}
	if dss != nil && mb.dss != dss {
		syscall.SyscallN(r.ctx.Vtbl.OMSetDepthStencilState, ctx, uintptr(dss), 0)
		mb.dss = dss
	}
	if bs := r.blendStateFor(r.curBlendKey); bs != nil && mb.blend != bs {
		syscall.SyscallN(r.ctx.Vtbl.OMSetBlendState, ctx, uintptr(bs), 0, 0xFFFFFFFF)
		mb.blend = bs
	}

	// Textures: VS slots 0..1, PS slots 0..4 (only when they change).
	for i := 0; i < 2; i++ {
		var srv, samp unsafe.Pointer
		if t := r.modelTexVS[i]; t != nil {
			srv, samp = t.srv, t.ensureSampler()
		}
		if mb.vsTex[i] != srv || mb.vsSamp[i] != samp {
			syscall.SyscallN(r.ctx.Vtbl.VSSetShaderResources, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&srv)))
			syscall.SyscallN(r.ctx.Vtbl.VSSetSamplers, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&samp)))
			mb.vsTex[i], mb.vsSamp[i] = srv, samp
		}
	}
	for i := 0; i < 5; i++ {
		var srv, samp unsafe.Pointer
		if t := r.modelTexPS[i]; t != nil {
			srv, samp = t.srv, t.ensureSampler()
		}
		if mb.psTex[i] != srv || mb.psSamp[i] != samp {
			syscall.SyscallN(r.ctx.Vtbl.PSSetShaderResources, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&srv)))
			syscall.SyscallN(r.ctx.Vtbl.PSSetSamplers, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&samp)))
			mb.psTex[i], mb.psSamp[i] = srv, samp
		}
	}

	// Geometry.
	if mb.vb != vb {
		stride := uint32(unsafe.Sizeof(d3dModelVertex{}))
		var zoff uint32
		syscall.SyscallN(r.ctx.Vtbl.IASetVertexBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&vb)),
			uintptr(unsafe.Pointer(&stride)), uintptr(unsafe.Pointer(&zoff)))
		mb.vb = vb
	}
	if mb.ib != ib {
		syscall.SyscallN(r.ctx.Vtbl.IASetIndexBuffer, ctx, uintptr(ib), uintptr(42) /*DXGI_FORMAT_R32_UINT*/, 0)
		mb.ib = ib
	}
	if topo := d3d11TopologyFor(mode); mb.topology != topo {
		syscall.SyscallN(r.ctx.Vtbl.IASetPrimitiveTopology, ctx, uintptr(topo))
		mb.topology = topo
	}
	syscall.SyscallN(r.ctx.Vtbl.DrawIndexed, ctx, uintptr(uint32(count)), uintptr(uint32(offset/4)), 0)

	r.modelDrawCount++
	if r.modelDrawCount == 1 {
		m := mgl.Mat4(r.modelCBData.Model)
		v := mgl.Mat4(r.modelCBData.View)
		p := mgl.Mat4(r.modelCBData.Projection)
		fp := r.modelFirstPos
		clip := p.Mul4(v).Mul4(m).Mul4x1([4]float32{fp[0], fp[1], fp[2], 1})
		ndc := [3]float32{0, 0, 0}
		if clip[3] != 0 {
			ndc = [3]float32{clip[0] / clip[3], clip[1] / clip[3], clip[2] / clip[3]}
		}
		LogMessage("[D3D11] clip0=(%.3f,%.3f,%.3f,%.3f) ndc=(%.3f,%.3f,%.3f) mrow0=(%.3f,%.3f,%.3f,%.3f) prow2=(%.3f,%.3f,%.3f,%.3f)",
			clip[0], clip[1], clip[2], clip[3], ndc[0], ndc[1], ndc[2],
			m[0], m[1], m[2], m[3], p[2], p[6], p[10], p[14])
	}
	if r.modelDrawCount <= 3 || r.modelDrawCount%120 == 0 {
		srvOK := false
		if t := r.modelTexPS[0]; t != nil && t.srv != nil {
			srvOK = true
		}
		LogMessage("[D3D11] model draw #%d count=%d offset=%d buf=%d flags=(tex=%.0f nmap=%.0f unlit=%.0f alpha=%.0f thr=%.2f) misc=(%.2f,%.2f) light0=(%.2f,%.2f,%.2f) base=(%.2f,%.2f,%.2f,%.2f) mult=(%.2f,%.2f,%.2f) add=(%.2f,%.2f,%.2f) fr=(%.2f,%.2f,%.2f) uvT=(%.2f,%.2f,%.2f) srv=%v",
			r.modelDrawCount, count, offset, r.modelActiveBuf,
			r.modelCBData.Flags[0], r.modelCBData.Flags[1], r.modelCBData.Flags2[0], r.modelCBData.Flags[1], r.modelCBData.Flags2[2],
			r.modelCBData.Misc[0], r.modelCBData.Misc[1],
			r.modelCBData.Lights[0][1][0], r.modelCBData.Lights[0][1][1], r.modelCBData.Lights[0][1][2],
			r.modelCBData.BaseColor[0], r.modelCBData.BaseColor[1], r.modelCBData.BaseColor[2], r.modelCBData.BaseColor[3],
			r.modelCBData.MultColor[0], r.modelCBData.MultColor[1], r.modelCBData.MultColor[2],
			r.modelCBData.AddColor[0], r.modelCBData.AddColor[1], r.modelCBData.AddColor[2],
			r.modelCBData.FrameParams[0], r.modelCBData.FrameParams[1], r.modelCBData.FrameParams[2],
			r.modelCBData.TexTransform[0], r.modelCBData.TexTransform[5], r.modelCBData.TexTransform[15], srvOK)
	}

	// The sprite pipeline cache is stale now (different shaders/layout/CB/textures).
	// Only the sprite cache is dropped: modelBound stays valid across the
	// primitives of the same scene.
	r.bound = d3dBound{}
}

// d3dModelBound tracks what is currently bound by the model pipeline so
// consecutive primitives only rebind what differs.
type d3dModelBound struct {
	valid    bool
	raster   unsafe.Pointer
	dss      unsafe.Pointer
	blend    unsafe.Pointer
	vsTex    [2]unsafe.Pointer
	vsSamp   [2]unsafe.Pointer
	psTex    [5]unsafe.Pointer
	psSamp   [5]unsafe.Pointer
	vb, ib   unsafe.Pointer
	topology uint32
}
