// Direct3D 11 rendering backend for Ikemen GO (Windows).
//
// Milestone 1 scope: the 2D sprite pipeline (textures, default sprite
// shader ported to HLSL, blending, scissor, present). 3D model/shadow/
// cubemap features report as disabled; custom GLSL sprite shaders are
// rejected and fall back to the default pipeline. The font renderer is a
// placeholder (no text) until the glyph renderer lands.
package main

import (
	"fmt"
	"runtime"
	"syscall"
	"time"
	"unsafe"

	mgl "github.com/go-gl/mathgl/mgl32"
)

// ---------------------------------------------------------------------------
// HLSL sprite shader (port of shaders/sprite.vert.glsl + sprite.frag.glsl)
// ---------------------------------------------------------------------------

const d3d11SpriteHLSL = `
cbuffer CB : register(b0) {
	float4x4 modelview;
	float4x4 projection;
	float4 x1x2x4x3;
	float4 tint;
	float3 add; float _pad0;
	float3 mult; float _pad1;
	float alpha; float gray; float hue; int mask;
	uint isFlat; uint isRgba; uint isTrapez; uint neg;
	float iTime; float aspectRatio; float sTime; float _pad2;
	float2 iResolution; float2 vpOffset;
	float4 p[16];
};

struct VSIn {
	float2 pos : POSITION;
	float2 uv : TEXCOORD0;
};

struct VSOut {
	float4 pos : SV_POSITION;
	float2 uv : TEXCOORD0;
};

VSOut VSMain(VSIn vin) {
	VSOut o;
	o.pos = mul(projection, mul(modelview, float4(vin.pos, 0.0, 1.0)));
	o.uv = vin.uv;
	return o;
}

Texture2D tex : register(t0);
Texture2D pal : register(t1);
SamplerState samp : register(s0);

float glslMod(float x, float y) { return x - y * floor(x / y); }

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
	colorhsv.x = glslMod(colorhsv.x + dhue, 1.0);
	return hsv2rgb(colorhsv);
}

float4 PSMain(float4 spos : SV_POSITION, float2 texcoord : TEXCOORD0) : SV_TARGET {
	float4 c;
	float3 neg_base = float3(1.0, 1.0, 1.0);
	float3 final_add = add;
	float4 final_mul = float4(mult.x, mult.y, mult.z, alpha);

	if (isFlat != 0) {
		c = tint;
		neg_base *= c.a;
		final_add *= c.a;
		final_mul.rgb *= alpha;
	} else {
		float2 uv = texcoord;
		if (isTrapez != 0) {
			float2 bounds = lerp(x1x2x4x3.zw, x1x2x4x3.xy, uv.y);
			float gap = bounds[1] - bounds[0];
			if (abs(gap) < 0.0001) gap = 0.0001;
			float fragX = spos.x - vpOffset.x;
			uv.x = (fragX - bounds[0]) / gap;
		}
		c = tex.Sample(samp, uv);
		if (isRgba != 0) {
			if (mask == -1) c.a = 1.0;
			neg_base *= c.a;
			final_add *= c.a;
			final_mul.rgb *= alpha;
		} else {
			c = pal.Sample(samp, float2(c.r * 0.9966, 0.5));
			if (mask == -1) c.a = 1.0;
		}
	}

	if (hue != 0.0) {
		c.rgb = hue_shift(c.rgb, hue);
	}
	if (neg != 0) {
		c.rgb = neg_base - c.rgb;
	}
	float desat = (c.r + c.g + c.b) / 3.0;
	c.rgb = lerp(desat.xxx, c.rgb, 1.0 - gray);
	c.rgb += final_add;
	c *= final_mul;
	if (isFlat == 0) {
		c.rgb = lerp(c.rgb, tint.rgb * c.a, tint.a);
	}
	return c;
}
`

const d3d11BlitHLSL = `
Texture2D blitTex : register(t0);
SamplerState blitSamp : register(s0);
struct BI {
	float2 pos : POSITION;
	float2 uv : TEXCOORD0;
};
struct BO {
	float4 pos : SV_POSITION;
	float2 uv : TEXCOORD0;
};
BO BlitVS(BI v) {
	BO o;
	o.pos = float4(v.pos, 0.0, 1.0);
	o.uv = v.uv;
	return o;
}
float4 BlitPS(BO i) : SV_TARGET {
	return blitTex.Sample(blitSamp, i.uv);
}
`

// Mirror of the HLSL cbuffer above (512 bytes incl. float4 p[16] array).
type d3dSpriteCB struct {
	Modelview   [16]float32
	Projection  [16]float32
	X1X2X4X3    [4]float32
	Tint        [4]float32
	Add         [3]float32
	_           float32
	Mult        [3]float32
	_           float32
	Alpha       float32
	Gray        float32
	Hue         float32
	Mask        int32
	IsFlat      uint32
	IsRgba      uint32
	IsTrapez    uint32
	Neg         uint32
	ITime       float32
	AspectRatio float32
	STime       float32
	_           float32
	IResolution [2]float32
	VpOffset    [2]float32
	P           [16][4]float32
}

// ---------------------------------------------------------------------------
// Textures
// ---------------------------------------------------------------------------

type Texture_D3D11 struct {
	r       *Renderer_D3D11
	tex     unsafe.Pointer // ID3D11Texture2D
	srv     unsafe.Pointer // ID3D11ShaderResourceView
	sampler unsafe.Pointer // ID3D11SamplerState (lazily created)
	width   int32
	height  int32
	depth   int32
	filter  bool
	format  uint32

	mag, min, ws, wt TextureSamplingParam
	hasParams        bool
	useMips          bool
	createdMips      bool

	lastMag, lastMin, lastWs, lastWt TextureSamplingParam
}

func d3dRelease(p unsafe.Pointer) {
	if p != nil {
		(*d3dObject)(p).release()
	}
}

func (t *Texture_D3D11) IsValid() bool {
	return t != nil && t.tex != nil && t.width != 0 && t.height != 0
}

func (t *Texture_D3D11) GetWidth() int32  { return t.width }
func (t *Texture_D3D11) GetHeight() int32 { return t.height }

func (t *Texture_D3D11) releaseSRV() {
	d3dRelease(t.srv)
	t.srv = nil
}

func (t *Texture_D3D11) releaseTex() {
	t.releaseSRV()
	d3dRelease(t.sampler)
	t.sampler = nil
	d3dRelease(t.tex)
	t.tex = nil
}

// pickFormat chooses a DXGI format from the GL-style depth hint and the
// actual data length. Returns (format, bytesPerPixelOut).
func (t *Texture_D3D11) pickFormat(dataLen int) (uint32, int) {
	n := int64(t.width) * int64(t.height)
	if n <= 0 {
		return dxgiFormatR8G8B8A8UNORM, 4
	}
	if dataLen > 0 {
		switch int64(dataLen) {
		case n:
			return dxgiFormatR8UNORM, 1
		case n * 2:
			if t.depth == 16 {
				return dxgiFormatR8G8B8A8UNORM, 4 // RGB565 expanded
			}
			return dxgiFormatR8G8B8A8UNORM, 4
		case n * 3:
			return dxgiFormatR8G8B8A8UNORM, 4
		case n * 4:
			if t.depth == 128 {
				return dxgiFormatR8G8B8A8UNORM, 4
			}
			return dxgiFormatR8G8B8A8UNORM, 4
		}
	}
	switch t.depth {
	case 8:
		return dxgiFormatR8UNORM, 1
	case 96:
		return dxgiFormatR16G16B16A16Float, 8
	case 128:
		return dxgiFormatR32G32B32A32Float, 16
	default:
		return dxgiFormatR8G8B8A8UNORM, 4
	}
}

// convertRows converts packed source rows into the destination format's
// byte layout. Handles R8, RGB565, RGB24 -> RGBA8 and passthrough RGBA8.
func convertRows(data []byte, w, h, srcBpp, stride int, format uint32) ([]byte, uint32) {
	if stride <= 0 {
		stride = w * srcBpp
	}
	dstBpp := 4
	if format == dxgiFormatR8UNORM {
		dstBpp = 1
	}
	if srcBpp == dstBpp && stride == w*srcBpp {
		return data, uint32(stride)
	}
	out := make([]byte, w*h*dstBpp)
	for y := 0; y < h; y++ {
		srcRow := data[y*stride:]
		dstRow := out[y*w*dstBpp:]
		switch {
		case format == dxgiFormatR8UNORM:
			for x := 0; x < w; x++ {
				dstRow[x] = srcRow[x*srcBpp]
			}
		case srcBpp == 2: // RGB565
			for x := 0; x < w; x++ {
				v := uint16(srcRow[x*2]) | uint16(srcRow[x*2+1])<<8
				r5 := (v >> 11) & 0x1f
				g6 := (v >> 5) & 0x3f
				b5 := v & 0x1f
				dstRow[x*4] = byte(r5<<3 | r5>>2)
				dstRow[x*4+1] = byte(g6<<2 | g6>>4)
				dstRow[x*4+2] = byte(b5<<3 | b5>>2)
				dstRow[x*4+3] = 0xff
			}
		case srcBpp == 3: // RGB24
			for x := 0; x < w; x++ {
				dstRow[x*4] = srcRow[x*3]
				dstRow[x*4+1] = srcRow[x*3+1]
				dstRow[x*4+2] = srcRow[x*3+2]
				dstRow[x*4+3] = 0xff
			}
		default: // 4 -> 4 (stride copy)
			copy(dstRow, srcRow[:w*4])
		}
	}
	return out, uint32(w * dstBpp)
}

func (t *Texture_D3D11) ensureTexture(format uint32, data []byte, pitch uint32) {
	r := t.r
	if r == nil || r.dev == nil {
		return
	}
	if t.tex != nil && t.format != format {
		t.releaseTex()
	}
	// An upload must never read past the staging buffer: pad short payloads.
	need := int(pitch) * int(t.height)
	if data != nil && len(data) < need {
		padded := make([]byte, need)
		copy(padded, data)
		data = padded
	}
	if t.tex == nil {
		desc := d3dTexture2DDesc{
			Width: uint32(t.width), Height: uint32(t.height),
			MipLevels: 1, ArraySize: 1, Format: format,
			SampleDesc: dxgiSampleDesc{Count: 1},
			Usage:      d3dUsageDefault,
			BindFlags:  d3dBindShaderResource,
		}
		if t.useMips {
			// Full mip chain; GenerateMips() fills it from level 0. This needs
			// BIND_RENDER_TARGET + RESOURCE_MISC_GENERATE_MIPS, and MipLevels 0
			// is only valid without initial data (the full subresource array
			// would have to be supplied otherwise).
			desc.MipLevels = 0
			desc.BindFlags = d3dBindShaderResource | d3dBindRenderTarget
			desc.MiscFlags = d3d11ResourceMiscGenerateMips
		}
		var initPtr uintptr
		var initData d3dSubresourceData
		if data != nil && !t.useMips {
			initData = d3dSubresourceData{PSysMem: uintptr(unsafe.Pointer(&data[0])), SysMemPitch: pitch}
			initPtr = uintptr(unsafe.Pointer(&initData))
		}
		var texObj *d3dObject
		hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateTexture2D,
			uintptr(unsafe.Pointer(r.dev)),
			uintptr(unsafe.Pointer(&desc)),
			initPtr,
			uintptr(unsafe.Pointer(&texObj)),
		)
		if !hrOK(hr) {
			LogMessage("[D3D11] CreateTexture2D failed (hr=0x%08x) %dx%d fmt=%d", uint32(hr), t.width, t.height, format)
			return
		}
		t.tex = unsafe.Pointer(texObj)
		t.format = format
		srvDesc := d3dSRVDesc{Format: format, ViewDimension: 4} // D3D11_SRV_DIMENSION_TEXTURE2D
		srvDesc.Texture2D.MipLevels = ^uint32(0)
		var srvObj *d3dObject
		hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateShaderResourceView,
			uintptr(unsafe.Pointer(r.dev)),
			uintptr(t.tex),
			uintptr(unsafe.Pointer(&srvDesc)),
			uintptr(unsafe.Pointer(&srvObj)),
		)
		if !hrOK(hr) {
			LogMessage("[D3D11] CreateShaderResourceView failed (hr=0x%08x)", uint32(hr))
			t.releaseTex()
			return
		}
		t.srv = unsafe.Pointer(srvObj)
		t.createdMips = t.useMips
	} else if data != nil && !t.useMips {
		box := d3dBox{Left: 0, Top: 0, Front: 0, Right: uint32(t.width), Bottom: uint32(t.height), Back: 1}
		syscall.SyscallN(r.ctx.Vtbl.UpdateSubresource, r.ctxPtr(), uintptr(t.tex), 0,
			uintptr(unsafe.Pointer(&box)),
			uintptr(unsafe.Pointer(&data[0])),
			uintptr(pitch), 0)
	}
	if data != nil && t.useMips && t.tex != nil {
		// Upload level 0 on a full-chain texture, then generate the chain.
		box := d3dBox{Left: 0, Top: 0, Front: 0, Right: uint32(t.width), Bottom: uint32(t.height), Back: 1}
		syscall.SyscallN(r.ctx.Vtbl.UpdateSubresource, r.ctxPtr(), uintptr(t.tex), 0,
			uintptr(unsafe.Pointer(&box)),
			uintptr(unsafe.Pointer(&data[0])),
			uintptr(pitch), 0)
	}
	if t.useMips && t.srv != nil {
		syscall.SyscallN(r.ctx.Vtbl.GenerateMips, r.ctxPtr(), uintptr(t.srv))
	}
}

func (t *Texture_D3D11) SetData(data []byte) {
	if t.width <= 0 || t.height <= 0 {
		return
	}
	format, _ := t.pickFormat(len(data))
	var converted []byte
	var pitch uint32
	if data != nil {
		srcBpp := len(data) / int(t.width*t.height)
		if srcBpp < 1 {
			srcBpp = 1
		}
		converted, pitch = convertRows(data, int(t.width), int(t.height), srcBpp, 0, format)
	}
	t.ensureTexture(format, converted, pitch)
}

func (t *Texture_D3D11) SetSubData(data []byte, x, y, width, height, stride int32) {
	if t.width <= 0 || t.height <= 0 || width <= 0 || height <= 0 ||
		x < 0 || y < 0 || x+width > t.width || y+height > t.height {
		return
	}
	format, _ := t.pickFormat(0)
	if t.tex == nil {
		t.ensureTexture(format, nil, 0)
		if t.tex == nil {
			return
		}
	}
	if data == nil {
		return
	}
	srcBpp := t.depth / 8
	if srcBpp < 1 {
		srcBpp = 1
	}
	if t.format == dxgiFormatR8UNORM {
		srcBpp = 1
	}
	converted, pitch := convertRows(data, int(width), int(height), int(srcBpp), int(stride), t.format)
	box := d3dBox{Left: uint32(x), Top: uint32(y), Front: 0, Right: uint32(x + width), Bottom: uint32(y + height), Back: 1}
	syscall.SyscallN(t.r.ctx.Vtbl.UpdateSubresource, t.r.ctxPtr(), uintptr(t.tex), 0,
		uintptr(unsafe.Pointer(&box)),
		uintptr(unsafe.Pointer(&converted[0])),
		uintptr(pitch), 0)
}

func (t *Texture_D3D11) SetDataG(data []byte, mag, min, ws, wt TextureSamplingParam) {
	prevMips := t.useMips
	t.mag, t.min, t.ws, t.wt = mag, min, ws, wt
	t.hasParams = true
	t.useMips = min == TextureSamplingFilterNearestMipMapNearest ||
		min == TextureSamplingFilterLinearMipMapNearest ||
		min == TextureSamplingFilterNearestMipMapLinear ||
		min == TextureSamplingFilterLinearMipMapLinear
	// The sampler is state on the texture object in GL, but a separate
	// ID3D11SamplerState here: invalidate the cached sampler whenever the
	// parameters change so ensureSampler() rebuilds it.
	if t.sampler != nil {
		if t.mag != t.lastMag || t.min != t.lastMin || t.ws != t.lastWs || t.wt != t.lastWt {
			d3dRelease(t.sampler)
			t.sampler = nil
		}
	}
	t.lastMag, t.lastMin, t.lastWs, t.lastWt = mag, min, ws, wt
	// A texture created without a mip chain cannot gain GenerateMips later:
	// recreate the resource when the mip requirement flips.
	if t.tex != nil && t.useMips != prevMips {
		t.releaseTex()
	}
	t.SetData(data)
}

func (t *Texture_D3D11) SetPixelData(data []float32) {
	if t.width <= 0 || t.height <= 0 {
		return
	}
	n := int(t.width * t.height)
	if len(data) == 0 {
		// Keep current content; just (re)allocate if needed.
		t.ensureTexture(dxgiFormatR32G32B32A32Float, nil, 0)
		return
	}
	raw := unsafe.Slice((*byte)(unsafe.Pointer(&data[0])), len(data)*4)
	var format uint32
	var pitch uint32
	var payload []byte
	switch {
	case len(data) >= n*4:
		format = dxgiFormatR32G32B32A32Float
		payload = raw[:n*16]
		pitch = uint32(t.width * 16)
	case len(data) >= n*3:
		// Expand float32 RGB -> RGBA32F with alpha = 1.0 (no precision loss,
		// unlike the previous float16 slot copy which corrupted the data).
		format = dxgiFormatR32G32B32A32Float
		payload = make([]byte, n*16)
		for i := 0; i < n; i++ {
			copy(payload[i*16:i*16+12], raw[i*12:i*12+12])
			*(*float32)(unsafe.Pointer(&payload[i*16+12])) = 1.0
		}
		pitch = uint32(t.width * 16)
	case len(data) >= n:
		format = dxgiFormatR32Float
		payload = raw[:n*4]
		pitch = uint32(t.width * 4)
	default:
		// Too little data: zero-fill the remainder so the upload never reads
		// out of bounds.
		format = dxgiFormatR32G32B32A32Float
		payload = make([]byte, n*16)
		copy(payload, raw)
		pitch = uint32(t.width * 16)
	}
	t.ensureTexture(format, payload, pitch)
}

func (t *Texture_D3D11) CopyData(src *Texture) {
	if src == nil {
		return
	}
	s, ok := (*src).(*Texture_D3D11)
	if !ok || s == nil || s.tex == nil {
		return
	}
	if s.width != t.width || s.height != t.height || s.format != t.format {
		return
	}
	if t.tex == nil {
		t.ensureTexture(s.format, nil, 0)
		if t.tex == nil {
			return
		}
	}
	syscall.SyscallN(t.r.ctx.Vtbl.CopyResource, t.r.ctxPtr(), uintptr(t.tex), uintptr(s.tex))
}

// samplerState (re)creates the texture's sampler from its parameters.
func (t *Texture_D3D11) ensureSampler() unsafe.Pointer {
	if t.sampler != nil {
		return t.sampler
	}
	r := t.r
	filter := uint32(0)                           // POINT
	au, av, aw := uint32(3), uint32(3), uint32(3) // CLAMP
	if t.hasParams {
		filter = d3d11FilterFor(t.mag, t.min)
		au = d3d11WrapFor(t.ws)
		av = d3d11WrapFor(t.wt)
		aw = av
	} else if t.filter {
		filter = 0x14 // MIN_MAG_LINEAR_MIP_POINT
	}
	desc := d3dSamplerDesc{
		Filter: filter, AddressU: au, AddressV: av, AddressW: aw,
		MaxAnisotropy: 1, ComparisonFunc: 1,
		MinLOD: 0, MaxLOD: 3.402823466e38,
	}
	var samp *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateSamplerState,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)),
		uintptr(unsafe.Pointer(&samp)),
	)
	if !hrOK(hr) {
		// Fall back to point sampling.
		desc.Filter = 0
		hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateSamplerState,
			uintptr(unsafe.Pointer(r.dev)),
			uintptr(unsafe.Pointer(&desc)),
			uintptr(unsafe.Pointer(&samp)),
		)
		if !hrOK(hr) {
			LogMessage("[D3D11] CreateSamplerState failed (hr=0x%08x)", uint32(hr))
			return nil
		}
	}
	t.sampler = unsafe.Pointer(samp)
	return t.sampler
}

func d3d11FilterFor(mag, min TextureSamplingParam) uint32 {
	lin := func(p TextureSamplingParam) bool {
		return p == TextureSamplingFilterLinear ||
			p == TextureSamplingFilterLinearMipMapNearest ||
			p == TextureSamplingFilterLinearMipMapLinear
	}
	mipLin := func(p TextureSamplingParam) bool {
		return p == TextureSamplingFilterNearestMipMapLinear ||
			p == TextureSamplingFilterLinearMipMapLinear
	}
	var f uint32
	if lin(min) {
		f |= 0x10
	}
	if lin(mag) {
		f |= 0x4
	}
	if mipLin(min) {
		f |= 0x1
	}
	return f
}

func d3d11WrapFor(p TextureSamplingParam) uint32 {
	switch p {
	case TextureSamplingWrapRepeat:
		return 1 // WRAP
	case TextureSamplingWrapMirroredRepeat:
		return 2 // MIRROR
	default:
		return 3 // CLAMP
	}
}

// ---------------------------------------------------------------------------
// Renderer
// ---------------------------------------------------------------------------

type d3dBlendKey struct {
	eq     BlendEquation
	src    BlendFunc
	dst    BlendFunc
	enable bool
}

// d3dBound mirrors what is currently bound on the immediate context, so that
// bindCommon only issues the calls that change something.
type d3dBound struct {
	pipeline bool // shaders, input layout and constant buffers
	srvOK    [8]bool
	srv      [8]unsafe.Pointer
	samp     [8]unsafe.Pointer
	rast     unsafe.Pointer
	blend    unsafe.Pointer
	dss      unsafe.Pointer
	vb, ib   unsafe.Pointer
	topology uint32
}

type Renderer_D3D11 struct {
	bound      d3dBound
	latencySet bool // DXGI queue limited to one frame

	dev     *d3dDevice
	ctx     *d3dContext
	factory *dxgiFactory
	swap    *dxgiSwapChain
	rtv     unsafe.Pointer
	backTex unsafe.Pointer

	swapW, swapH int32
	featureLevel uint32
	vsync        int
	needClear    bool

	// Intermediate render target: the scene is drawn here at the internal
	// resolution (sys.scrrect), like GL33's FBO, so BeginFrame(false) can
	// preserve content across frames (DISCARD swapchains cannot).
	rtTex      unsafe.Pointer
	rtRTV      unsafe.Pointer
	rtSRV      unsafe.Pointer
	resolveTex unsafe.Pointer
	rtSamples  uint32
	rtW        int32
	rtH        int32

	// Pre-Present snapshot of the back buffer (screenshot/video source).
	snap      unsafe.Pointer
	snapW     int32
	snapH     int32
	snapFresh bool // snap holds this frame's content

	blitVS    unsafe.Pointer
	blitPS    unsafe.Pointer
	blitSamp  unsafe.Pointer
	blitVB    unsafe.Pointer
	blitScale bool
	blitReady bool

	warnedPost bool

	vs     unsafe.Pointer
	ps     unsafe.Pointer
	layout unsafe.Pointer
	cb     unsafe.Pointer
	vb     unsafe.Pointer
	vbCap  int // capacity in bytes
	ib     unsafe.Pointer
	ibCap  int

	cbData      d3dSpriteCB
	cbDirty     bool
	boundTex    [8]*Texture_D3D11
	vertexCount int
	indexCount  int
	topology    uint32

	blendCache  map[d3dBlendKey]unsafe.Pointer
	curBlendKey d3dBlendKey
	blendSet    bool
	rasterSc    unsafe.Pointer // scissor enabled
	rasterNoSc  unsafe.Pointer // scissor disabled
	scissorOn   bool
	scissorRect [4]int32

	staging    unsafe.Pointer
	stagingW   int32
	stagingH   int32
	clearColor [4]float32

	// 3D model pipeline (glTF): see render_d3d11_model_windows.go
	modelReady     bool
	modelVS        unsafe.Pointer
	modelPS        unsafe.Pointer
	modelLayout    unsafe.Pointer
	modelCB        unsafe.Pointer
	modelCBData    d3dModelCB
	modelCBDirty   bool
	modelDepthTex  unsafe.Pointer
	modelDSV       unsafe.Pointer
	modelDepthW    int32
	modelDepthH    int32
	modelVB        [2]unsafe.Pointer
	modelVBCap     [2]int
	modelVBData    [2][]byte
	modelIB        [2]unsafe.Pointer
	modelIBCap     [2]int
	modelActiveBuf uint32
	modelPackedVB  unsafe.Pointer
	modelPackedCap int
	modelTexVS     [2]*Texture_D3D11
	modelTexPS     [5]*Texture_D3D11
	dssOff         unsafe.Pointer
	dssOnWrite     unsafe.Pointer
	dssOnNoWrite   unsafe.Pointer
	rastCullNone   unsafe.Pointer
	rastCullBackCW unsafe.Pointer
	rastCullBackCC unsafe.Pointer
	modelDSS       unsafe.Pointer
	modelRaster    unsafe.Pointer
	modelInPass    bool
	modelDrawCount  uint64
	modelPackLogged bool
	modelFirstPos   [3]float32
	modelPackCache  map[d3dModelPackKey]unsafe.Pointer
	modelCurrentVB  unsafe.Pointer
	modelDrawNanos  int64
	modelDrawCalls  int
	modelBound      d3dModelBound
}

func newD3D11Renderers() (Renderer, FontRenderer) {
	return &Renderer_D3D11{}, &FontRenderer_D3D11{}
}

func (r *Renderer_D3D11) ctxPtr() uintptr {
	return uintptr(unsafe.Pointer(r.ctx))
}

func (r *Renderer_D3D11) GetName() string { return "Direct3D 11" }

func (r *Renderer_D3D11) DebugInfo() string {
	return fmt.Sprintf("Direct3D 11 (feature level 0x%x)", r.featureLevel)
}

func (r *Renderer_D3D11) Init() {
	if err := d3d11LoadLibraries(); err != nil {
		panic(err)
	}
	dev, ctx, fl, err := d3d11CreateDevice()
	if err != nil {
		panic(err)
	}
	r.dev, r.ctx, r.featureLevel = dev, ctx, fl

	factory, err := dxgiCreateFactory()
	if err != nil {
		panic(err)
	}
	r.factory = factory

	wminfo, _ := sys.window.GetWMInfo()
	var hwnd uintptr
	if wminfo != nil {
		hwnd = uintptr(wminfo.GetWindowsInfo().Window)
	}
	if hwnd == 0 {
		panic(fmt.Errorf("d3d11: could not obtain HWND from SDL window"))
	}

	ww, wh := sys.window.GetSize()
	if ww <= 0 || wh <= 0 {
		ww, wh = 1280, 720
	}
	desc := dxgiSwapChainDesc{
		BufferDesc: dxgiModeDesc{
			Width: uint32(ww), Height: uint32(wh),
			RefreshRate: dxgiRational{Numerator: 60, Denominator: 1},
			Format:      dxgiFormatR8G8B8A8UNORM,
		},
		SampleDesc:   dxgiSampleDesc{Count: 1},
		BufferUsage:  d3dBindRenderTarget,
		BufferCount:  2,
		OutputWindow: hwnd,
		Windowed:     1,
		SwapEffect:   0, // DISCARD
	}
	var swap *dxgiSwapChain
	hr, _, _ := syscall.SyscallN(factory.Vtbl.CreateSwapChain,
		uintptr(unsafe.Pointer(factory)),
		uintptr(unsafe.Pointer(dev)),
		uintptr(unsafe.Pointer(&desc)),
		uintptr(unsafe.Pointer(&swap)),
	)
	if !hrOK(hr) {
		panic(fmt.Errorf("d3d11: CreateSwapChain failed (hr=0x%08x)", uint32(hr)))
	}
	// Alt+Enter must not toggle fullscreen through DXGI.
	syscall.SyscallN(factory.Vtbl.MakeWindowAssociation, uintptr(unsafe.Pointer(factory)), uintptr(hwnd), uintptr(0x3) /* DXGI_MWA_NO_WINDOW_CHANGES|DXGI_MWA_NO_ALT_ENTER */)
	r.swap = swap
	r.swapW, r.swapH = int32(ww), int32(wh)
	r.createRTV()
	r.latencySet = d3dSetMaxFrameLatency(dev, 1)

	// Shaders (prefer shader model 5.0, fall back to 4.0).
	var vsBytes, psBytes []byte
	var shErr error
	for _, ver := range []string{"5_0", "4_0"} {
		if vsBytes, shErr = d3dCompileHLSL([]byte(d3d11SpriteHLSL), "VSMain", "vs_"+ver); shErr != nil {
			continue
		}
		if psBytes, shErr = d3dCompileHLSL([]byte(d3d11SpriteHLSL), "PSMain", "ps_"+ver); shErr != nil {
			continue
		}
		break
	}
	if shErr != nil || vsBytes == nil {
		panic(fmt.Errorf("d3d11: shader compile failed: %v", shErr))
	}
	var vsObj, psObj *d3dObject
	hr, _, _ = syscall.SyscallN(dev.Vtbl.CreateVertexShader,
		uintptr(unsafe.Pointer(dev)),
		uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))), 0,
		uintptr(unsafe.Pointer(&vsObj)))
	if !hrOK(hr) {
		panic(fmt.Errorf("d3d11: CreateVertexShader failed (hr=0x%08x)", uint32(hr)))
	}
	r.vs = unsafe.Pointer(vsObj)
	hr, _, _ = syscall.SyscallN(dev.Vtbl.CreatePixelShader,
		uintptr(unsafe.Pointer(dev)),
		uintptr(unsafe.Pointer(&psBytes[0])), uintptr(uint32(len(psBytes))), 0,
		uintptr(unsafe.Pointer(&psObj)))
	if !hrOK(hr) {
		panic(fmt.Errorf("d3d11: CreatePixelShader failed (hr=0x%08x)", uint32(hr)))
	}
	r.ps = unsafe.Pointer(psObj)

	posName, _ := windowsBytePtr("POSITION")
	uvName, _ := windowsBytePtr("TEXCOORD")
	elems := [2]d3dInputElementDesc{
		{SemanticName: posName, SemanticIndex: 0, Format: 16, AlignedByteOffset: 0},
		{SemanticName: uvName, SemanticIndex: 0, Format: 16, AlignedByteOffset: 8},
	}
	var layoutObj *d3dObject
	hr, _, _ = syscall.SyscallN(dev.Vtbl.CreateInputLayout,
		uintptr(unsafe.Pointer(dev)),
		uintptr(unsafe.Pointer(&elems[0])), uintptr(2),
		uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))),
		uintptr(unsafe.Pointer(&layoutObj)))
	if !hrOK(hr) {
		panic(fmt.Errorf("d3d11: CreateInputLayout failed (hr=0x%08x)", uint32(hr)))
	}
	r.layout = unsafe.Pointer(layoutObj)

	// Dynamic constant buffer (512 bytes) and vertex buffer.
	r.cb = r.createBuffer(uint32(unsafe.Sizeof(d3dSpriteCB{})), d3dUsageDynamic, d3dBindConstantBuffer, d3dCPUAccessWrite)
	r.vbCap = 64 * 1024
	r.vb = r.createBuffer(uint32(r.vbCap), d3dUsageDynamic, d3dBindVertexBuffer, d3dCPUAccessWrite)
	r.ibCap = 64 * 1024
	r.ib = r.createBuffer(uint32(r.ibCap), d3dUsageDynamic, d3dBindIndexBuffer, d3dCPUAccessWrite)
	if r.cb == nil || r.vb == nil || r.ib == nil {
		panic(fmt.Errorf("d3d11: buffer creation failed"))
	}

	r.blendCache = make(map[d3dBlendKey]unsafe.Pointer)
	r.rasterNoSc = r.createRasterizer(false)
	r.rasterSc = r.createRasterizer(true)
	r.needClear = true
	r.topology = d3dPrimitiveTopologyTriangleStrip

	// 3D model pipeline (optional: a compile failure leaves models disabled).
	r.initModelPipeline()
}

func windowsBytePtr(s string) (*byte, error) {
	p, err := BytePtrFromString(s)
	return (*byte)(unsafe.Pointer(p)), err
}

// BytePtrFromString is a tiny local wrapper to avoid importing x/sys/windows
// in more than one place.
func BytePtrFromString(s string) (*byte, error) {
	b := []byte(s)
	out := make([]byte, len(b)+1)
	copy(out, b)
	return &out[0], nil
}

func (r *Renderer_D3D11) createBuffer(size uint32, usage, bind, cpuAccess uint32) unsafe.Pointer {
	desc := d3dBufferDesc{ByteWidth: size, Usage: usage, BindFlags: bind, CPUAccessFlags: cpuAccess}
	var obj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateBuffer,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)), 0,
		uintptr(unsafe.Pointer(&obj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] CreateBuffer(%d) failed (hr=0x%08x)", size, uint32(hr))
		return nil
	}
	return unsafe.Pointer(obj)
}

func (r *Renderer_D3D11) createRasterizer(scissor bool) unsafe.Pointer {
	desc := d3dRasterizerDesc{
		FillMode: 3, CullMode: 1, DepthClipEnable: 1,
	}
	if scissor {
		desc.ScissorEnable = 1
	}
	var obj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateRasterizerState,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)),
		uintptr(unsafe.Pointer(&obj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] CreateRasterizerState failed (hr=0x%08x)", uint32(hr))
		return nil
	}
	return unsafe.Pointer(obj)
}

func (r *Renderer_D3D11) createRTV() {
	d3dRelease(r.rtv)
	r.rtv = nil
	d3dRelease(r.backTex)
	r.backTex = nil
	var texObj *d3dObject
	hr, _, _ := syscall.SyscallN(r.swap.Vtbl.GetBuffer,
		uintptr(unsafe.Pointer(r.swap)), 0,
		uintptr(unsafe.Pointer(&iidID3D11Texture2D[0])),
		uintptr(unsafe.Pointer(&texObj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] GetBuffer failed (hr=0x%08x)", uint32(hr))
		return
	}
	r.backTex = unsafe.Pointer(texObj)
	var rtvObj *d3dObject
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateRenderTargetView,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(r.backTex), 0,
		uintptr(unsafe.Pointer(&rtvObj)))
	if !hrOK(hr) {
		LogMessage("[D3D11] CreateRenderTargetView failed (hr=0x%08x)", uint32(hr))
		return
	}
	r.rtv = unsafe.Pointer(rtvObj)
	d3dRelease(r.staging)
	r.staging = nil
	r.stagingW, r.stagingH = 0, 0
	d3dRelease(r.snap)
	r.snap = nil
	r.snapW, r.snapH = 0, 0
}

func (r *Renderer_D3D11) Close() {
	d3dRelease(r.rtv)
	d3dRelease(r.backTex)
	d3dRelease(r.rtRTV)
	d3dRelease(r.rtSRV)
	d3dRelease(r.resolveTex)
	d3dRelease(r.rtTex)
	d3dRelease(r.snap)
	d3dRelease(r.blitVS)
	d3dRelease(r.blitPS)
	d3dRelease(r.blitSamp)
	d3dRelease(r.blitVB)
	d3dRelease(r.staging)
	d3dRelease(r.layout)
	d3dRelease(r.vs)
	d3dRelease(r.ps)
	d3dRelease(r.cb)
	d3dRelease(r.vb)
	d3dRelease(r.ib)
	d3dRelease(r.rasterSc)
	d3dRelease(r.rasterNoSc)
	r.releaseModelPipeline()
	for _, b := range r.blendCache {
		d3dRelease(b)
	}
	if r.swap != nil {
		r.swap.release()
	}
	if r.factory != nil {
		r.factory.release()
	}
	if r.ctx != nil {
		r.ctx.release()
	}
	if r.dev != nil {
		r.dev.release()
	}
}

// recreateRT builds the intermediate render target at the internal resolution.
// With MSAA enabled the target is multisampled and resolved into a
// single-sample texture before the blit (MSAA textures cannot be sampled).
func (r *Renderer_D3D11) recreateRT(width, height int32) {
	d3dRelease(r.rtRTV)
	r.rtRTV = nil
	d3dRelease(r.rtSRV)
	r.rtSRV = nil
	d3dRelease(r.resolveTex)
	r.resolveTex = nil
	d3dRelease(r.rtTex)
	r.rtTex = nil
	r.rtSamples = 1
	r.rtW, r.rtH = 0, 0
	if width <= 0 || height <= 0 || r.dev == nil {
		return
	}
	samples := uint32(1)
	if sys.msaa > 0 {
		want := uint32(sys.msaa)
		for want > 1 {
			var levels uint32
			hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CheckMultisampleQualityLevels,
				uintptr(unsafe.Pointer(r.dev)), uintptr(dxgiFormatR8G8B8A8UNORM),
				uintptr(want), uintptr(unsafe.Pointer(&levels)))
			if hrOK(hr) && levels > 0 {
				samples = want
				break
			}
			want >>= 1
		}
	}
	bind := uint32(d3dBindRenderTarget)
	if samples == 1 {
		bind |= d3dBindShaderResource
	}
	desc := d3dTexture2DDesc{
		Width: uint32(width), Height: uint32(height), MipLevels: 1, ArraySize: 1,
		Format: dxgiFormatR8G8B8A8UNORM, SampleDesc: dxgiSampleDesc{Count: samples},
		Usage: d3dUsageDefault, BindFlags: bind,
	}
	var texObj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateTexture2D,
		uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&desc)), 0,
		uintptr(unsafe.Pointer(&texObj)))
	if !hrOK(hr) || texObj == nil {
		LogMessage("[D3D11] recreateRT CreateTexture2D failed (hr=0x%08x)", uint32(hr))
		return
	}
	r.rtTex = unsafe.Pointer(texObj)
	r.rtSamples = samples
	var rtvObj *d3dObject
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateRenderTargetView,
		uintptr(unsafe.Pointer(r.dev)), uintptr(r.rtTex), 0,
		uintptr(unsafe.Pointer(&rtvObj)))
	if hrOK(hr) && rtvObj != nil {
		r.rtRTV = unsafe.Pointer(rtvObj)
	}
	srvTarget := r.rtTex
	if samples > 1 {
		resolveDesc := desc
		resolveDesc.SampleDesc = dxgiSampleDesc{Count: 1}
		resolveDesc.BindFlags = d3dBindShaderResource
		var resolveObj *d3dObject
		hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateTexture2D,
			uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&resolveDesc)), 0,
			uintptr(unsafe.Pointer(&resolveObj)))
		if !hrOK(hr) || resolveObj == nil {
			LogMessage("[D3D11] recreateRT resolve texture failed (hr=0x%08x)", uint32(hr))
			return
		}
		r.resolveTex = unsafe.Pointer(resolveObj)
		srvTarget = r.resolveTex
	}
	srvDesc := d3dSRVDesc{Format: dxgiFormatR8G8B8A8UNORM, ViewDimension: 4}
	srvDesc.Texture2D.MipLevels = ^uint32(0)
	var srvObj *d3dObject
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreateShaderResourceView,
		uintptr(unsafe.Pointer(r.dev)), uintptr(srvTarget),
		uintptr(unsafe.Pointer(&srvDesc)), uintptr(unsafe.Pointer(&srvObj)))
	if hrOK(hr) && srvObj != nil {
		r.rtSRV = unsafe.Pointer(srvObj)
	}
	if r.rtRTV != nil {
		black := [4]float32{0, 0, 0, 1}
		syscall.SyscallN(r.ctx.Vtbl.ClearRenderTargetView, r.ctxPtr(), uintptr(r.rtRTV), uintptr(unsafe.Pointer(&black[0])))
	}
	r.rtW, r.rtH = width, height
	r.createModelDepth(width, height)
}

func (r *Renderer_D3D11) BeginFrame(clearColor bool) {
	// Changing render targets can unbind SRVs behind our back.
	r.invalidateBindings()
	ww, wh := sys.window.GetSize()
	if ww > 0 && wh > 0 && (int32(ww) != r.swapW || int32(wh) != r.swapH) {
		if r.rtv != nil {
			syscall.SyscallN(r.ctx.Vtbl.OMSetRenderTargets, r.ctxPtr(), 0, 0, 0)
		}
		d3dRelease(r.rtv)
		r.rtv = nil
		d3dRelease(r.backTex)
		r.backTex = nil
		hr, _, _ := syscall.SyscallN(r.swap.Vtbl.ResizeBuffers,
			uintptr(unsafe.Pointer(r.swap)), 0,
			uintptr(ww), uintptr(wh),
			uintptr(dxgiFormatR8G8B8A8UNORM), 0)
		if hrOK(hr) {
			r.swapW, r.swapH = int32(ww), int32(wh)
			r.createRTV()
		} else {
			LogMessage("[D3D11] ResizeBuffers failed (hr=0x%08x)", uint32(hr))
		}
	}
	gw, gh := sys.scrrect[2], sys.scrrect[3]
	if gw <= 0 || gh <= 0 {
		gw, gh = r.swapW, r.swapH
	}
	if r.rtTex == nil || r.rtW != gw || r.rtH != gh {
		r.recreateRT(gw, gh)
	}
	if r.rtRTV == nil {
		if r.rtv != nil {
			syscall.SyscallN(r.ctx.Vtbl.OMSetRenderTargets, r.ctxPtr(), 1, uintptr(unsafe.Pointer(&r.rtv)), 0)
		}
		return
	}
	var rtDSV uintptr
	if r.modelDSV != nil {
		rtDSV = uintptr(r.modelDSV)
	}
	syscall.SyscallN(r.ctx.Vtbl.OMSetRenderTargets, r.ctxPtr(), 1, uintptr(unsafe.Pointer(&r.rtRTV)), rtDSV)
	vp := d3dViewport{
		TopLeftX: float32(sys.scrrect[0]), TopLeftY: float32(sys.scrrect[1]),
		Width: float32(gw), Height: float32(gh),
		MinDepth: 0, MaxDepth: 1,
	}
	syscall.SyscallN(r.ctx.Vtbl.RSSetViewports, r.ctxPtr(), 1, uintptr(unsafe.Pointer(&vp)))
	r.cbData.VpOffset = [2]float32{float32(sys.scrrect[0]), float32(sys.scrrect[1])}
	r.cbDirty = true
	if clearColor || r.needClear {
		syscall.SyscallN(r.ctx.Vtbl.ClearRenderTargetView, r.ctxPtr(), uintptr(r.rtRTV), uintptr(unsafe.Pointer(&r.clearColor[0])))
		r.needClear = false
	}
	// GL33 clears the depth buffer every frame; sprites need no depth here.
}

func (r *Renderer_D3D11) EndFrame() {
	r.presentFrame()
}

func (r *Renderer_D3D11) Await() {
	if r.ctx == nil {
		return
	}
	syscall.SyscallN(r.ctx.Vtbl.Flush, r.ctxPtr())
	// DXGI limits the queue to one frame (see Init), with or without vsync.
	// Only fall back to a full GPU wait if that limit could not be set.
	if !r.latencySet {
		r.waitIdle()
	}
}

// waitIdle blocks until the device context queue is empty (event query).
// A fresh query is used per call: ending an already-pending query is invalid.
func (r *Renderer_D3D11) waitIdle() {
	desc := d3dQueryDesc{Query: 0 /* D3D11_QUERY_EVENT */}
	var obj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateQuery,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)),
		uintptr(unsafe.Pointer(&obj)))
	if !hrOK(hr) || obj == nil {
		return
	}
	defer obj.release()
	ctx := r.ctxPtr()
	syscall.SyscallN(r.ctx.Vtbl.End, ctx, uintptr(unsafe.Pointer(obj)))
	syscall.SyscallN(r.ctx.Vtbl.Flush, ctx)
	for i := 0; i < 5000; i++ {
		var done uint32
		hr, _, _ := syscall.SyscallN(r.ctx.Vtbl.GetData, ctx, uintptr(unsafe.Pointer(obj)), uintptr(unsafe.Pointer(&done)), 4, 0)
		if hrOK(hr) {
			return
		}
		time.Sleep(1 * time.Millisecond)
	}
}

// ensureBlit lazily builds the back-buffer blit resources.
func (r *Renderer_D3D11) ensureBlit() {
	if r.blitReady && r.blitVS != nil && r.blitPS != nil && r.blitVB != nil {
		linear := sys.cfg.Video.WindowScaleMode
		if r.blitSamp == nil || r.blitScale != linear {
			d3dRelease(r.blitSamp)
			r.blitSamp = nil
			f := uint32(0)
			if linear {
				f = 0x15 // MIN_MAG_MIP_LINEAR
			}
			desc := d3dSamplerDesc{Filter: f, AddressU: 3, AddressV: 3, AddressW: 3,
				MaxAnisotropy: 1, ComparisonFunc: 1, MinLOD: 0, MaxLOD: 3.402823466e38}
			var obj *d3dObject
			hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateSamplerState,
				uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&desc)),
				uintptr(unsafe.Pointer(&obj)))
			if hrOK(hr) && obj != nil {
				r.blitSamp = unsafe.Pointer(obj)
			}
			r.blitScale = linear
		}
		return
	}
	var vsBytes, psBytes []byte
	var err error
	for _, ver := range []string{"5_0", "4_0"} {
		if vsBytes, err = d3dCompileHLSL([]byte(d3d11BlitHLSL), "BlitVS", "vs_"+ver); err != nil {
			continue
		}
		if psBytes, err = d3dCompileHLSL([]byte(d3d11BlitHLSL), "BlitPS", "ps_"+ver); err != nil {
			continue
		}
		break
	}
	if err != nil || vsBytes == nil {
		LogMessage("[D3D11] blit shader compile failed: %v", err)
		return
	}
	var vsObj, psObj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateVertexShader,
		uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))), 0,
		uintptr(unsafe.Pointer(&vsObj)))
	if !hrOK(hr) || vsObj == nil {
		return
	}
	r.blitVS = unsafe.Pointer(vsObj)
	hr, _, _ = syscall.SyscallN(r.dev.Vtbl.CreatePixelShader,
		uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&psBytes[0])), uintptr(uint32(len(psBytes))), 0,
		uintptr(unsafe.Pointer(&psObj)))
	if !hrOK(hr) || psObj == nil {
		return
	}
	r.blitPS = unsafe.Pointer(psObj)
	// D3D texture coordinates have their origin at the top-left while NDC
	// (-1,-1) is the bottom-left of the viewport: swap V in the quad so the
	// blit does not flip the scene vertically.
	verts := [16]float32{-1, -1, 0, 1, 1, -1, 1, 1, -1, 1, 0, 0, 1, 1, 1, 0}
	r.blitVB = r.createBuffer(uint32(len(verts)*4), d3dUsageDynamic, d3dBindVertexBuffer, d3dCPUAccessWrite)
	if r.blitVB == nil {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ = syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.blitVB), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if hrOK(hr) && mapped.PData != 0 {
		dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), len(verts)*4)
		copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&verts[0])), len(verts)*4))
		syscall.SyscallN(r.ctx.Vtbl.Unmap, r.ctxPtr(), uintptr(r.blitVB), 0)
	}
	r.blitReady = true
}

// presentFrame resolves the intermediate render target onto the swap chain,
// snapshots the back buffer for screenshots, then presents.
func (r *Renderer_D3D11) presentFrame() {
	defer r.invalidateBindings()
	pfStart := time.Now()
	if !r.warnedPost && len(sys.cfg.Video.ExternalShaders) > 0 {
		r.warnedPost = true
		LogMessage("[D3D11] external GLSL post-processing shaders are not supported in v1")
	}
	if r.rtv == nil || r.rtTex == nil {
		r.presentOnly()
		return
	}
	r.ensureBlit()
	ctx := r.ctxPtr()
	if r.rtSamples > 1 && r.resolveTex != nil {
		// MSAA targets cannot be sampled: resolve into the single-sample copy.
		syscall.SyscallN(r.ctx.Vtbl.ResolveSubresource, ctx,
			uintptr(r.resolveTex), 0, uintptr(r.rtTex), 0,
			uintptr(dxgiFormatR8G8B8A8UNORM))
	}
	black := [4]float32{0, 0, 0, 1}
	syscall.SyscallN(r.ctx.Vtbl.OMSetRenderTargets, ctx, 1, uintptr(unsafe.Pointer(&r.rtv)), 0)
	syscall.SyscallN(r.ctx.Vtbl.ClearRenderTargetView, ctx, uintptr(r.rtv), uintptr(unsafe.Pointer(&black[0])))
	x, y, width, height := sys.window.GetScaledViewportSize()
	if width <= 0 || height <= 0 {
		width, height = r.swapW, r.swapH
	}
	vp := d3dViewport{TopLeftX: float32(x), TopLeftY: float32(y), Width: float32(width), Height: float32(height), MinDepth: 0, MaxDepth: 1}
	syscall.SyscallN(r.ctx.Vtbl.RSSetViewports, ctx, 1, uintptr(unsafe.Pointer(&vp)))
	syscall.SyscallN(r.ctx.Vtbl.VSSetShader, ctx, uintptr(r.blitVS), 0, 0)
	syscall.SyscallN(r.ctx.Vtbl.PSSetShader, ctx, uintptr(r.blitPS), 0, 0)
	syscall.SyscallN(r.ctx.Vtbl.IASetInputLayout, ctx, uintptr(r.layout))
	// Reset blending/scissor state left over from the scene (GL33 does the
	// same in EndFrame) so the blit is opaque and full-screen.
	opaque := r.blendStateFor(d3dBlendKey{enable: false})
	if opaque != nil {
		syscall.SyscallN(r.ctx.Vtbl.OMSetBlendState, ctx, uintptr(opaque), 0, 0xFFFFFFFF)
	}
	r.scissorOn = false
	if r.rasterNoSc != nil {
		syscall.SyscallN(r.ctx.Vtbl.RSSetState, ctx, uintptr(r.rasterNoSc))
	}
	stride := uint32(16)
	off := uint32(0)
	syscall.SyscallN(r.ctx.Vtbl.IASetVertexBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.blitVB)), uintptr(unsafe.Pointer(&stride)), uintptr(unsafe.Pointer(&off)))
	srv := r.rtSRV
	syscall.SyscallN(r.ctx.Vtbl.PSSetShaderResources, ctx, 0, 1, uintptr(unsafe.Pointer(&srv)))
	samp := r.blitSamp
	syscall.SyscallN(r.ctx.Vtbl.PSSetSamplers, ctx, 0, 1, uintptr(unsafe.Pointer(&samp)))
	syscall.SyscallN(r.ctx.Vtbl.IASetPrimitiveTopology, ctx, uintptr(d3dPrimitiveTopologyTriangleStrip))
	syscall.SyscallN(r.ctx.Vtbl.Draw, ctx, 4, 0)
	// Screenshot/video source: snapshot the composed back buffer before
	// Present (a DISCARD swap chain invalidates it afterwards). Skip the
	// full-frame copy when nothing will read it back this frame.
	if sys.isTakingScreenshot || videoRecorder != nil {
		r.snapshotBack()
		r.snapFresh = true
	} else {
		r.snapFresh = false
	}
	sync := r.vsync
	if sync < 0 {
		sync = 1
	}
	if sync > 4 {
		sync = 4
	}
	p0 := time.Now()
	hr, _, _ := syscall.SyscallN(r.swap.Vtbl.Present, uintptr(unsafe.Pointer(r.swap)), uintptr(uint32(sync)), 0)
	presentDur := time.Since(p0)
	if !hrOK(hr) {
		LogMessage("[D3D11] Present failed (hr=0x%08x)", uint32(hr))
	}
	if sys.frameLogEnabled {
		LogMessage("[d3d11] present=%dms frame=%dms modelDraw=%dms calls=%d",
			presentDur.Milliseconds(), time.Since(pfStart).Milliseconds(),
			r.modelDrawNanos/1e6, r.modelDrawCalls)
	}
	r.modelDrawNanos = 0
	r.modelDrawCalls = 0
}

// presentOnly presents without a scene (device/resources missing).
func (r *Renderer_D3D11) presentOnly() {
	sync := r.vsync
	if sync < 0 {
		sync = 1
	}
	if sync > 4 {
		sync = 4
	}
	syscall.SyscallN(r.swap.Vtbl.Present, uintptr(unsafe.Pointer(r.swap)), uintptr(uint32(sync)), 0)
}

// snapshotBack copies the current back buffer into r.snap before Present.
func (r *Renderer_D3D11) snapshotBack() {
	if r.backTex == nil {
		return
	}
	if r.snap == nil || r.snapW != r.swapW || r.snapH != r.swapH {
		d3dRelease(r.snap)
		r.snap = nil
		desc := d3dTexture2DDesc{
			Width: uint32(r.swapW), Height: uint32(r.swapH), MipLevels: 1, ArraySize: 1,
			Format: dxgiFormatR8G8B8A8UNORM, SampleDesc: dxgiSampleDesc{Count: 1},
			Usage: d3dUsageDefault, BindFlags: d3dBindShaderResource,
		}
		var obj *d3dObject
		hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateTexture2D,
			uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&desc)), 0,
			uintptr(unsafe.Pointer(&obj)))
		if !hrOK(hr) || obj == nil {
			return
		}
		r.snap = unsafe.Pointer(obj)
		r.snapW, r.snapH = r.swapW, r.swapH
	}
	syscall.SyscallN(r.ctx.Vtbl.CopyResource, r.ctxPtr(), uintptr(r.snap), uintptr(r.backTex))
}

func (r *Renderer_D3D11) IsModelEnabled() bool  { return r.modelReady }
func (r *Renderer_D3D11) IsShadowEnabled() bool { return false } // --- Custom shaders: unsupported in v1 (GLSL), fall back to default ---

var d3d11CustomShaderWarned = map[string]bool{}

func (r *Renderer_D3D11) LoadCustomSpriteShader(shaderName string, shaderData []byte) uint32 {
	if !d3d11CustomShaderWarned[shaderName] {
		d3d11CustomShaderWarned[shaderName] = true
		LogMessage("[D3D11] Custom GLSL sprite shader '%s' not supported, using default pipeline", shaderName)
	}
	return 0
}

func (r *Renderer_D3D11) UnloadCustomSpriteShader(shaderName string) {}

func (r *Renderer_D3D11) SetSpritePipeline(shaderName string) {}

func (r *Renderer_D3D11) SetCustomUniforms(params [16]float32) {
	// GL exposes p0..p15 as individual floats; the HLSL array is float4
	// p[16], so map scalar i to the i-th float of the flattened array.
	for i := 0; i < 16; i++ {
		r.cbData.P[i/4][i%4] = params[i]
	}
	r.cbDirty = true
}

func (r *Renderer_D3D11) NeedsGrabPass() bool { return false }

func (r *Renderer_D3D11) ResolveBackBuffer() Texture { return nil }

// --- Blending ---

func d3d11BlendFactor(f BlendFunc) uint32 {
	switch f {
	case BlendOne:
		return d3dBlendOne
	case BlendZero:
		return d3dBlendZero
	case BlendSrcAlpha:
		return d3dBlendSrcAlpha
	case BlendOneMinusSrcAlpha:
		return d3dBlendInvSrcAlpha
	case BlendDstColor:
		return d3dBlendDstColor
	case BlendOneMinusDstColor:
		return d3dBlendInvDstColor
	}
	return d3dBlendOne
}

func (r *Renderer_D3D11) blendStateFor(key d3dBlendKey) unsafe.Pointer {
	if s, ok := r.blendCache[key]; ok {
		return s
	}
	var desc d3dBlendDesc
	for i := range desc.RenderTarget {
		desc.RenderTarget[i] = d3dRenderTargetBlendDesc{RenderTargetWriteMask: 0x0F}
	}
	if key.enable {
		op := uint32(d3dBlendOpAdd)
		if key.eq == BlendReverseSubtract {
			op = d3dBlendOpRevSubtract
		}
		sb := d3d11BlendFactor(key.src)
		db := d3d11BlendFactor(key.dst)
		for i := range desc.RenderTarget {
			desc.RenderTarget[i] = d3dRenderTargetBlendDesc{
				BlendEnable: 1, SrcBlend: sb, DestBlend: db, BlendOp: op,
				SrcBlendAlpha: sb, DestBlendAlpha: db, BlendOpAlpha: op,
				RenderTargetWriteMask: 0x0F,
			}
		}
	}
	var obj *d3dObject
	hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateBlendState,
		uintptr(unsafe.Pointer(r.dev)),
		uintptr(unsafe.Pointer(&desc)),
		uintptr(unsafe.Pointer(&obj)))
	if !hrOK(hr) {
		return nil
	}
	s := unsafe.Pointer(obj)
	r.blendCache[key] = s
	return s
}

func (r *Renderer_D3D11) EnableBlending(eq BlendEquation, src, dst BlendFunc) {
	r.curBlendKey = d3dBlendKey{eq: eq, src: src, dst: dst, enable: true}
	r.blendSet = true
}

func (r *Renderer_D3D11) DisableBlending() {
	r.curBlendKey = d3dBlendKey{enable: false}
	r.blendSet = true
}

// --- Shadow/Cubemap: unsupported (disabled) ---

func (r *Renderer_D3D11) prepareShadowMapPipeline(bufferIndex uint32) {}
func (r *Renderer_D3D11) setShadowMapPipeline(doubleSided, invertFrontFace, useUV, useNormal, useTangent, useVertColor, useJoint0, useJoint1 bool, numVertices, vertAttrOffset uint32) {
}
func (r *Renderer_D3D11) ReleaseShadowPipeline()                                {}
func (r *Renderer_D3D11) RenderCubeMap(envTexture Texture, cubeTexture Texture) {}
func (r *Renderer_D3D11) RenderFilteredCubeMap(distribution int32, cubeTexture Texture, filteredTexture Texture, mipmapLevel, sampleCount int32, roughness float32) {
}
func (r *Renderer_D3D11) RenderLUT(distribution int32, cubeTexture Texture, lutTexture Texture, sampleCount int32) {
}
func (r *Renderer_D3D11) SetShadowMapUniformI(name string, val int)               {}
func (r *Renderer_D3D11) SetShadowMapUniformF(name string, values ...float32)     {}
func (r *Renderer_D3D11) SetShadowMapUniformFv(name string, values []float32)     {}
func (r *Renderer_D3D11) SetShadowMapUniformMatrix(name string, value []float32)  {}
func (r *Renderer_D3D11) SetShadowMapUniformMatrix3(name string, value []float32) {}
func (r *Renderer_D3D11) SetShadowMapTexture(name string, t Texture)              {}
func (r *Renderer_D3D11) SetShadowFrameTexture(i uint32)                          {}
func (r *Renderer_D3D11) SetShadowFrameCubeTexture(i uint32)                      {}
func (r *Renderer_D3D11) RenderShadowMapElements(mode PrimitiveMode, count, offset int) {
	// Shadows are disabled in v1 (IsShadowEnabled() == false); GL33 only
	// reaches this path with shadows on, so draw nothing here.
	_ = mode
	_ = count
	_ = offset
}

// --- Textures (factories) ---

func (r *Renderer_D3D11) newTexture(width, height, depth int32, filter bool) Texture {
	return r.wrapTexture(width, height, depth, filter)
}

// wrapTexture creates a texture with a finalizer releasing its D3D objects,
// mirroring the GL33 backend's finalizer: without it every dropped texture
// leaks GPU memory for the whole session.
func (r *Renderer_D3D11) wrapTexture(width, height, depth int32, filter bool) *Texture_D3D11 {
	t := &Texture_D3D11{r: r, width: width, height: height, depth: depth, filter: filter}
	runtime.SetFinalizer(t, func(tx *Texture_D3D11) {
		// D3D11 is not thread-safe: release on the main thread like GL33.
		sys.queuePixelTask(func() {
			tx.releaseTex()
		})
	})
	// The D3D texture is created lazily by ensureTexture(), once the real
	// format is known: eager RGBA allocation here was discarded and
	// recreated for every 8-bit sprite.
	return t
}

func (r *Renderer_D3D11) newPaletteTexture() Texture {
	return r.wrapTexture(256, 1, 32, false)
}

func (r *Renderer_D3D11) newModelTexture(width, height, depth int32, filter bool) Texture {
	return r.wrapTexture(width, height, depth, filter)
}

func (r *Renderer_D3D11) newDataTexture(width, height int32) Texture {
	t := r.wrapTexture(width, height, 128, false)
	// GL33: NEAREST/CLAMP sampling, empty storage up front.
	t.SetDataG(nil, TextureSamplingFilterNearest, TextureSamplingFilterNearest,
		TextureSamplingWrapClampToEdge, TextureSamplingWrapClampToEdge)
	return t
}

func (r *Renderer_D3D11) newHDRTexture(width, height int32) Texture {
	t := r.wrapTexture(width, height, 128, false)
	// GL33: LINEAR/MIRRORED_REPEAT sampling.
	t.SetDataG(nil, TextureSamplingFilterLinear, TextureSamplingFilterLinear,
		TextureSamplingWrapMirroredRepeat, TextureSamplingWrapMirroredRepeat)
	return t
}

func (r *Renderer_D3D11) newCubeMapTexture(widthHeight int32, mipmap bool, lowestMipLevel int32) Texture {
	LogMessage("[D3D11] Cube map textures not supported in v1 backend")
	return r.wrapTexture(widthHeight, widthHeight, 128, false)
}

// --- ReadPixels / Scissor ---

func (r *Renderer_D3D11) ReadPixels(data []uint8, width, height int) {
	if r.backTex == nil || width <= 0 || height <= 0 {
		return
	}
	if r.staging == nil || r.stagingW != r.swapW || r.stagingH != r.swapH {
		d3dRelease(r.staging)
		r.staging = nil
		desc := d3dTexture2DDesc{
			Width: uint32(r.swapW), Height: uint32(r.swapH), MipLevels: 1, ArraySize: 1,
			Format: dxgiFormatR8G8B8A8UNORM, SampleDesc: dxgiSampleDesc{Count: 1},
			Usage: d3dUsageStaging, CPUAccessFlags: d3dCPUAccessRead,
		}
		var obj *d3dObject
		hr, _, _ := syscall.SyscallN(r.dev.Vtbl.CreateTexture2D,
			uintptr(unsafe.Pointer(r.dev)), uintptr(unsafe.Pointer(&desc)), 0,
			uintptr(unsafe.Pointer(&obj)))
		if !hrOK(hr) {
			return
		}
		r.staging = unsafe.Pointer(obj)
		r.stagingW, r.stagingH = r.swapW, r.swapH
	}
	snapTex := r.snap
	if snapTex == nil || !r.snapFresh {
		snapTex = r.backTex
	}
	box := d3dBox{Left: 0, Top: 0, Front: 0, Right: uint32(r.swapW), Bottom: uint32(r.swapH), Back: 1}
	syscall.SyscallN(r.ctx.Vtbl.CopySubresourceRegion, r.ctxPtr(), uintptr(r.staging), 0, 0, 0, 0, uintptr(snapTex), 0, uintptr(unsafe.Pointer(&box)))
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.staging), 0,
		uintptr(d3dMapRead), 0, uintptr(unsafe.Pointer(&mapped)))
	for i := 0; (!hrOK(hr) || mapped.PData == 0) && i < 100; i++ {
		time.Sleep(1 * time.Millisecond)
		hr, _, _ = syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.staging), 0,
			uintptr(d3dMapRead), 0, uintptr(unsafe.Pointer(&mapped)))
	}
	if !hrOK(hr) || mapped.PData == 0 {
		return
	}
	src := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), int(mapped.DepthPitch))
	rowBytes := width * 4
	if rowBytes > int(mapped.RowPitch) {
		rowBytes = int(mapped.RowPitch)
	}
	for y := 0; y < height; y++ {
		sy := int(r.swapH) - 1 - y // GL convention: first row is the bottom
		if sy < 0 || sy >= int(r.swapH) {
			continue
		}
		copy(data[y*width*4:y*width*4+rowBytes], src[sy*int(mapped.RowPitch):sy*int(mapped.RowPitch)+rowBytes])
	}
	syscall.SyscallN(r.ctx.Vtbl.Unmap, r.ctxPtr(), uintptr(r.staging), 0)
}

func (r *Renderer_D3D11) EnableScissor(x, y, width, height int32) {
	rect := [4]int32{x + sys.scrrect[0], y + sys.scrrect[1], x + sys.scrrect[0] + width, y + sys.scrrect[1] + height}
	if r.scissorOn && r.scissorRect == rect {
		return
	}
	r.scissorOn = true
	r.scissorRect = rect
	syscall.SyscallN(r.ctx.Vtbl.RSSetScissorRects, r.ctxPtr(), 1, uintptr(unsafe.Pointer(&rect[0])))
}

func (r *Renderer_D3D11) DisableScissor() {
	r.scissorOn = false
}

// --- Uniforms ---

func (r *Renderer_D3D11) SetUniformMatrix(name string, value []float32) {
	if len(value) < 16 {
		return
	}
	// mgl matrices are column-major ([16]float32), exactly what float4x4
	// (column-major) expects in HLSL, so upload without transposing.
	switch name {
	case "modelview":
		copy(r.cbData.Modelview[:], value[:16])
	case "projection":
		copy(r.cbData.Projection[:], value[:16])
	default:
		return
	}
	r.cbDirty = true
}

func (r *Renderer_D3D11) SetUniformI(name string, val int) {
	switch name {
	case "mask":
		r.cbData.Mask = int32(val)
	case "isFlat":
		r.cbData.IsFlat = uint32(val)
	case "isRgba":
		r.cbData.IsRgba = uint32(val)
	case "isTrapez":
		r.cbData.IsTrapez = uint32(val)
	case "neg":
		r.cbData.Neg = uint32(val)
	default:
		return
	}
	r.cbDirty = true
}

func (r *Renderer_D3D11) setVec(name string, values []float32) bool {
	switch name {
	case "tint":
		copy(r.cbData.Tint[:], values)
	case "x1x2x4x3":
		copy(r.cbData.X1X2X4X3[:], values)
	case "add":
		copy(r.cbData.Add[:], values)
	case "mult":
		copy(r.cbData.Mult[:], values)
	case "iResolution":
		copy(r.cbData.IResolution[:], values)
	default:
		return false
	}
	r.cbDirty = true
	return true
}

func (r *Renderer_D3D11) SetUniformF(name string, values ...float32) {
	if r.setVec(name, values) {
		return
	}
	switch name {
	case "alpha":
		if len(values) > 0 {
			r.cbData.Alpha = values[0]
		}
	case "gray":
		if len(values) > 0 {
			r.cbData.Gray = values[0]
		}
	case "hue":
		if len(values) > 0 {
			r.cbData.Hue = values[0]
		}
	case "iTime":
		if len(values) > 0 {
			r.cbData.ITime = values[0]
		}
	case "sTime":
		if len(values) > 0 {
			r.cbData.STime = values[0]
		}
	case "aspectRatio":
		if len(values) > 0 {
			r.cbData.AspectRatio = values[0]
		}
	default:
		return
	}
	r.cbDirty = true
}

func (r *Renderer_D3D11) SetUniformFv(name string, values []float32) {
	r.setVec(name, values)
}

func (r *Renderer_D3D11) SetTexture(name string, tex Texture) {
	slot := -1
	switch name {
	case "tex":
		slot = 0
	case "pal":
		slot = 1
	case "tex1":
		slot = 2
	case "tex2":
		slot = 3
	case "bgl_RenderedTexture":
		slot = 4
	default:
		return
	}
	if tex == nil {
		r.boundTex[slot] = nil
		return
	}
	if dt, ok := tex.(*Texture_D3D11); ok {
		r.boundTex[slot] = dt
	} else {
		r.boundTex[slot] = nil
	}
}

// --- Vertex data / drawing ---

func (r *Renderer_D3D11) ensureVB(bytes int) bool {
	if bytes <= r.vbCap && r.vb != nil {
		return true
	}
	d3dRelease(r.vb)
	capSize := r.vbCap * 2
	if capSize < bytes {
		capSize = bytes
	}
	if capSize < 64*1024 {
		capSize = 64 * 1024
	}
	r.vb = r.createBuffer(uint32(capSize), d3dUsageDynamic, d3dBindVertexBuffer, d3dCPUAccessWrite)
	if r.vb == nil {
		return false
	}
	r.vbCap = capSize
	return true
}

func (r *Renderer_D3D11) SetVertexData(values ...float32) {
	if len(values) == 0 {
		r.vertexCount = 0
		return
	}
	if !r.ensureVB(len(values) * 4) {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.vb), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if !hrOK(hr) || mapped.PData == 0 {
		return
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), len(values)*4)
	copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&values[0])), len(values)*4))
	syscall.SyscallN(r.ctx.Vtbl.Unmap, r.ctxPtr(), uintptr(r.vb), 0)
	r.vertexCount = len(values)
}

func (r *Renderer_D3D11) uploadCB() {
	if !r.cbDirty || r.cb == nil {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(r.ctx.Vtbl.Map, r.ctxPtr(), uintptr(r.cb), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if !hrOK(hr) || mapped.PData == 0 {
		return
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), int(unsafe.Sizeof(r.cbData)))
	copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&r.cbData)), int(unsafe.Sizeof(r.cbData))))
	syscall.SyscallN(r.ctx.Vtbl.Unmap, r.ctxPtr(), uintptr(r.cb), 0)
	r.cbDirty = false
}

// invalidateBindings must be called after any code path that changes context
// state behind bindCommon's back (blit, font pipeline, render target change).
func (r *Renderer_D3D11) invalidateBindings() {
	r.bound = d3dBound{}
	r.modelBound.valid = false
}

func (r *Renderer_D3D11) bindCommon() {
	// The 2D pipeline overwrites the shaders/buffers the model cache tracks.
	r.modelBound.valid = false
	r.uploadCB()
	ctx := r.ctxPtr()
	if !r.bound.pipeline {
		syscall.SyscallN(r.ctx.Vtbl.VSSetShader, ctx, uintptr(r.vs), 0, 0)
		syscall.SyscallN(r.ctx.Vtbl.PSSetShader, ctx, uintptr(r.ps), 0, 0)
		syscall.SyscallN(r.ctx.Vtbl.IASetInputLayout, ctx, uintptr(r.layout))
		syscall.SyscallN(r.ctx.Vtbl.VSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.cb)))
		syscall.SyscallN(r.ctx.Vtbl.PSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.cb)))
		r.bound.pipeline = true
	}
	// Textures + samplers per slot.
	for i := 0; i < 8; i++ {
		var srv, samp unsafe.Pointer
		if t := r.boundTex[i]; t != nil {
			srv = t.srv
			samp = t.ensureSampler()
		}
		if r.bound.srvOK[i] && r.bound.srv[i] == srv && r.bound.samp[i] == samp {
			continue
		}
		r.bound.srvOK[i], r.bound.srv[i], r.bound.samp[i] = true, srv, samp
		syscall.SyscallN(r.ctx.Vtbl.PSSetShaderResources, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&r.bound.srv[i])))
		syscall.SyscallN(r.ctx.Vtbl.PSSetSamplers, ctx, uintptr(i), 1, uintptr(unsafe.Pointer(&r.bound.samp[i])))
	}
	// Rasterizer (scissor).
	rast := r.rasterNoSc
	if r.scissorOn {
		rast = r.rasterSc
	}
	if rast != nil && rast != r.bound.rast {
		syscall.SyscallN(r.ctx.Vtbl.RSSetState, ctx, uintptr(rast))
		r.bound.rast = rast
	}
	// Blend state.
	if !r.blendSet {
		r.curBlendKey = d3dBlendKey{enable: false}
		r.blendSet = true
	}
	if bs := r.blendStateFor(r.curBlendKey); bs != nil && bs != r.bound.blend {
		syscall.SyscallN(r.ctx.Vtbl.OMSetBlendState, ctx, uintptr(bs), 0, 0xFFFFFFFF)
		r.bound.blend = bs
	}
	// The 2D sprite pass never uses depth (the depth buffer is for models).
	if r.dssOff != nil && r.bound.dss != r.dssOff {
		syscall.SyscallN(r.ctx.Vtbl.OMSetDepthStencilState, ctx, uintptr(r.dssOff), 0)
		r.bound.dss = r.dssOff
	}
}

func (r *Renderer_D3D11) bindGeometry(topology uint32) {
	ctx := r.ctxPtr()
	if r.bound.vb != r.vb {
		stride, offset := uint32(16), uint32(0)
		syscall.SyscallN(r.ctx.Vtbl.IASetVertexBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&r.vb)),
			uintptr(unsafe.Pointer(&stride)), uintptr(unsafe.Pointer(&offset)))
		r.bound.vb = r.vb
	}
	if r.bound.topology != topology {
		syscall.SyscallN(r.ctx.Vtbl.IASetPrimitiveTopology, ctx, uintptr(topology))
		r.bound.topology = topology
	}
}

func (r *Renderer_D3D11) RenderQuad() {
	if r.vb == nil || r.vertexCount < 16 {
		return
	}
	r.bindCommon()
	r.bindGeometry(d3dPrimitiveTopologyTriangleStrip)
	syscall.SyscallN(r.ctx.Vtbl.Draw, r.ctxPtr(), 4, 0)
}

func (r *Renderer_D3D11) RenderElements(mode PrimitiveMode, count, offset int) {
	if r.modelInPass {
		r.drawModelElements(mode, count, offset)
		return
	}
	if r.vb == nil || r.ib == nil || count <= 0 {
		return
	}
	r.bindCommon()
	r.bindGeometry(d3d11TopologyFor(mode))
	ctx := r.ctxPtr()
	if r.bound.ib != r.ib {
		syscall.SyscallN(r.ctx.Vtbl.IASetIndexBuffer, ctx, uintptr(r.ib), uintptr(42), 0) // DXGI_FORMAT_R32_UINT
		r.bound.ib = r.ib
	}
	syscall.SyscallN(r.ctx.Vtbl.DrawIndexed, ctx, uintptr(uint32(count)), uintptr(uint32(offset/4)), 0)
}

func d3d11TopologyFor(mode PrimitiveMode) uint32 {
	switch mode {
	case POINTS:
		return d3dPrimitiveTopologyPointList
	case LINES:
		return 2 // LINE_LIST
	case LINE_STRIP:
		return d3dPrimitiveTopologyLineStrip
	case TRIANGLES:
		return d3dPrimitiveTopologyTriangleList
	case TRIANGLE_STRIP:
		return d3dPrimitiveTopologyTriangleStrip
	default:
		return d3dPrimitiveTopologyTriangleList
	}
}

// d3dRemapGLDepth converts a GL-style projection (post-divide z in [-1,1])
// to D3D clip space (z in [0,1]) by folding the remap into the z row:
// z_d3d = 0.5*z_gl + 0.5*w.
// d3dRemapGLDepth converts a GL-style projection (post-divide z in [-1,1])
// to D3D clip space (z in [0,1]) by folding the remap into the z row:
// z_d3d = 0.5*z_gl + 0.5*w.
func d3dRemapGLDepth(m mgl.Mat4) mgl.Mat4 {
	out := m
	for c := 0; c < 4; c++ {
		z := out[c*4+2]
		w := out[c*4+3]
		out[c*4+2] = 0.5*z + 0.5*w
	}
	return out
}

func (r *Renderer_D3D11) PerspectiveProjectionMatrix(angle, aspect, near, far float32) mgl.Mat4 {
	return d3dRemapGLDepth(mgl.Perspective(angle, aspect, near, far))
}

func (r *Renderer_D3D11) OrthographicProjectionMatrix(left, right, bottom, top, near, far float32) mgl.Mat4 {
	return d3dRemapGLDepth(mgl.Ortho(left, right, bottom, top, near, far))
}

func (r *Renderer_D3D11) SetVSync(interval int) {
	r.vsync = interval
}

func (r *Renderer_D3D11) NewWorkerThread() bool { return false }

// d3dSetMaxFrameLatency limits how many frames DXGI may queue (default: 3).
func d3dSetMaxFrameLatency(dev *d3dDevice, frames uint32) bool {
	// IID_IDXGIDevice1 {77db970f-6276-48ba-ba28-070143b4392c}
	iid := [16]byte{0x0f, 0x97, 0xdb, 0x77, 0x76, 0x62, 0xba, 0x48,
		0xba, 0x28, 0x07, 0x01, 0x43, 0xb4, 0x39, 0x2c}
	type dxgiDevice1 struct{ vtbl *[14]uintptr }
	var dd *dxgiDevice1
	unk := (*d3dObject)(unsafe.Pointer(dev))
	hr, _, _ := syscall.SyscallN(unk.Vtbl.QueryInterface, uintptr(unsafe.Pointer(dev)),
		uintptr(unsafe.Pointer(&iid[0])), uintptr(unsafe.Pointer(&dd)))
	if !hrOK(hr) || dd == nil {
		return false
	}
	// Slot 12 = IDXGIDevice1::SetMaximumFrameLatency, slot 2 = Release.
	hr, _, _ = syscall.SyscallN(dd.vtbl[12], uintptr(unsafe.Pointer(dd)), uintptr(frames))
	syscall.SyscallN(dd.vtbl[2], uintptr(unsafe.Pointer(dd)))
	return hrOK(hr)
}
