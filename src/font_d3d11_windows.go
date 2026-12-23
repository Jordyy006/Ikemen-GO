// Direct3D 11 font renderer (port of font_gl33.go): freetype glyphs in
// texture atlases, drawn with an HLSL port of shaders/font.vert.glsl +
// shaders/font.frag.glsl.
package main

import (
	"fmt"
	"image"
	"io"
	"io/ioutil"
	"os"
	"syscall"
	"unsafe"

	"github.com/golang/freetype"
	"github.com/golang/freetype/truetype"
	"golang.org/x/image/font"
	"golang.org/x/image/math/fixed"
)

const d3d11FontHLSL = `
cbuffer FB : register(b0) {
	float4 textColor;
	float3 palAdd; float _padA;
	float3 palMul; float _padM;
	float palGray; float palHue; int palNeg; float _padN;
	float2 resolution; float _padR1; float _padR2;
};
Texture2D ftex : register(t0);
SamplerState fsamp : register(s0);
struct FI { float2 vert : POSITION; float2 vertTexCoord : TEXCOORD0; };
struct FO { float4 pos : SV_POSITION; float2 fragTexCoord : TEXCOORD0; };
FO FVSMain(FI v) {
	FO o;
	o.fragTexCoord = v.vertTexCoord;
	float2 res = resolution;
	if (res.x < 1.0) res.x = 1.0;
	if (res.y < 1.0) res.y = 1.0;
	float2 zeroToOne = v.vert / res;
	float2 zeroToTwo = zeroToOne * 2.0;
	float2 clipSpace = zeroToTwo - 1.0;
	// Top-left font coordinates -> NDC y-up, as in the GLSL font vertex shader.
	o.pos = float4(clipSpace * float2(1.0, -1.0), 0.0, 1.0);
	return o;
}
float glslModF(float x, float y) { return x - y * floor(x / y); }
float3 rgb2hsvF(float3 c) {
	float4 K = float4(0.0, -1.0 / 3.0, 2.0 / 3.0, -1.0);
	float4 p = lerp(float4(c.b, c.g, K.w, K.z), float4(c.g, c.b, K.x, K.y), step(c.b, c.g));
	float4 q = lerp(float4(p.x, p.y, p.w, c.r), float4(c.r, p.y, p.z, p.x), step(p.x, c.r));
	float d = q.x - min(q.w, q.y);
	float e = 1.0e-10;
	return float3(abs(q.z + (q.w - q.y) / (6.0 * d + e)), d / (q.x + e), q.x);
}
float3 hsv2rgbF(float3 c) {
	float4 K = float4(1.0, 2.0 / 3.0, 1.0 / 3.0, 3.0);
	float3 p = abs(frac(c.xxx + K.xyz) * 6.0 - K.www);
	return c.z * lerp(K.xxx, clamp(p - K.xxx, 0.0, 1.0), c.y);
}
float3 hueShiftF(float3 color, float dhue) {
	float3 ch = rgb2hsvF(color);
	ch.x = glslModF(ch.x + dhue, 1.0);
	return hsv2rgbF(ch);
}
float4 FPSMain(FO i) : SV_TARGET {
	float4 texColor = ftex.Sample(fsamp, i.fragTexCoord);
	float4 sampled = float4(1.0, 1.0, 1.0, texColor.r);
	float4 c = min(textColor, float4(1.0, 1.0, 1.0, 1.0)) * sampled;
	float3 addV = palAdd;
	float3 mulV = palMul;
	float grayV = palGray;
	float hueV = palHue;
	float negV = float(palNeg);
	if (hueV != 0.0) {
		c.rgb = hueShiftF(c.rgb, hueV);
	}
	if (negV > 0.5) {
		c.rgb = c.aaa - c.rgb;
	}
	float desatF = (c.r + c.g + c.b) / 3.0;
	c.rgb = lerp(desatF.xxx, c.rgb, 1.0 - grayV);
	c.rgb += addV * c.a;
	c.rgb *= mulV;
	return c;
}
`

type d3dFontCB struct {
	TextColor  [4]float32
	PalAdd     [3]float32
	_          float32
	PalMul     [3]float32
	_          float32
	PalGray    float32
	PalHue     float32
	PalNeg     int32
	_          float32
	Resolution [2]float32
	_          float32
	_          float32
}

type fontGlyphD3D struct {
	ch    character
	atlas int
}

type Font_D3D11 struct {
	fontChar     map[rune]*fontGlyphD3D
	ttf          *truetype.Font
	scale        int32
	windowWidth  int
	windowHeight int
	textures     []*TextureAtlas
	color        color
	shaderPalFX  ShaderPalFX
}

type FontRenderer_D3D11 struct {
	r       *Renderer_D3D11
	vs      unsafe.Pointer
	ps      unsafe.Pointer
	cb      unsafe.Pointer
	vb      unsafe.Pointer
	cbData  d3dFontCB
	cbDirty bool
}

func (r *FontRenderer_D3D11) Init(renderer interface{}) {
	if rd, ok := renderer.(*Renderer_D3D11); ok {
		r.r = rd
	}
	var vsBytes, psBytes []byte
	var err error
	for _, ver := range []string{"5_0", "4_0"} {
		if vsBytes, err = d3dCompileHLSL([]byte(d3d11FontHLSL), "FVSMain", "vs_"+ver); err != nil {
			continue
		}
		if psBytes, err = d3dCompileHLSL([]byte(d3d11FontHLSL), "FPSMain", "ps_"+ver); err != nil {
			continue
		}
		break
	}
	if err != nil || vsBytes == nil {
		LogMessage("[D3D11] font shader compile failed: %v", err)
		return
	}
	rd := r.r
	if rd == nil {
		return
	}
	var vsObj, psObj *d3dObject
	hr, _, _ := syscall.SyscallN(rd.dev.Vtbl.CreateVertexShader,
		uintptr(unsafe.Pointer(rd.dev)), uintptr(unsafe.Pointer(&vsBytes[0])), uintptr(uint32(len(vsBytes))), 0,
		uintptr(unsafe.Pointer(&vsObj)))
	if !hrOK(hr) || vsObj == nil {
		return
	}
	r.vs = unsafe.Pointer(vsObj)
	hr, _, _ = syscall.SyscallN(rd.dev.Vtbl.CreatePixelShader,
		uintptr(unsafe.Pointer(rd.dev)), uintptr(unsafe.Pointer(&psBytes[0])), uintptr(uint32(len(psBytes))), 0,
		uintptr(unsafe.Pointer(&psObj)))
	if !hrOK(hr) || psObj == nil {
		return
	}
	r.ps = unsafe.Pointer(psObj)
	r.cb = rd.createBuffer(uint32(unsafe.Sizeof(d3dFontCB{})), d3dUsageDynamic, d3dBindConstantBuffer, d3dCPUAccessWrite)
	batchBytes := int(MaxFontBatchSize) * 6 * 4 * 4
	r.vb = rd.createBuffer(uint32(batchBytes), d3dUsageDynamic, d3dBindVertexBuffer, d3dCPUAccessWrite)
}

func (r *FontRenderer_D3D11) LoadFont(file string, scale int32, windowWidth int, windowHeight int) (interface{}, error) {
	fd, err := os.Open(file)
	if err != nil {
		return nil, err
	}
	defer fd.Close()
	f, err := r.LoadTrueTypeFont(fd, scale, 32, 127, LeftToRight)
	if err != nil {
		return nil, err
	}
	f.windowWidth = windowWidth
	f.windowHeight = windowHeight
	return f, nil
}

func (f *Font_D3D11) SetColor(red, green, blue, alpha float32) {
	f.color.r = red
	f.color.g = green
	f.color.b = blue
	f.color.a = alpha
}

func (f *Font_D3D11) SetPalFX(state ShaderPalFX) { f.shaderPalFX = state }

func (f *Font_D3D11) UpdateResolution(windowWidth, windowHeight int) {
	f.windowWidth = windowWidth
	f.windowHeight = windowHeight
}

func (fr *FontRenderer_D3D11) uploadFontCB() {
	rd := fr.r
	if rd == nil || fr.cb == nil || !fr.cbDirty {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(rd.ctx.Vtbl.Map, rd.ctxPtr(), uintptr(fr.cb), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if hrOK(hr) && mapped.PData != 0 {
		dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), int(unsafe.Sizeof(fr.cbData)))
		copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&fr.cbData)), int(unsafe.Sizeof(fr.cbData))))
		syscall.SyscallN(rd.ctx.Vtbl.Unmap, rd.ctxPtr(), uintptr(fr.cb), 0)
	}
	fr.cbDirty = false
}

func (fr *FontRenderer_D3D11) setFontPipeline() {
	if r, ok := gfx.(*Renderer_D3D11); ok {
		defer r.invalidateBindings()
	}
	rd := fr.r
	if rd == nil {
		return
	}
	ctx := rd.ctxPtr()
	syscall.SyscallN(rd.ctx.Vtbl.VSSetShader, ctx, uintptr(fr.vs), 0, 0)
	syscall.SyscallN(rd.ctx.Vtbl.PSSetShader, ctx, uintptr(fr.ps), 0, 0)
	syscall.SyscallN(rd.ctx.Vtbl.IASetInputLayout, ctx, uintptr(rd.layout))
	syscall.SyscallN(rd.ctx.Vtbl.VSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&fr.cb)))
	syscall.SyscallN(rd.ctx.Vtbl.PSSetConstantBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&fr.cb)))
	stride := uint32(16)
	off := uint32(0)
	syscall.SyscallN(rd.ctx.Vtbl.IASetVertexBuffers, ctx, 0, 1, uintptr(unsafe.Pointer(&fr.vb)), uintptr(unsafe.Pointer(&stride)), uintptr(unsafe.Pointer(&off)))
	syscall.SyscallN(rd.ctx.Vtbl.IASetPrimitiveTopology, ctx, uintptr(d3dPrimitiveTopologyTriangleList))
}

func (f *Font_D3D11) Width(scale float32, spacingXAdd float32, fs string, argv ...interface{}) float32 {
	return f.widthRunes([]rune(fmt.Sprintf(fs, argv...)), scale, spacingXAdd)
}

func (f *Font_D3D11) Printf(x, y float32, xscl, yscl float32, spacingXAdd float32, align int32, blend bool, window [4]int32,
	rxadd float32, rot Rotation, projectionMode int32, fLength float32, rcx, rcy float32,
	fs string, argv ...interface{}) error {

	text := fmt.Sprintf(fs, argv...)
	indices := []rune(text)
	r := gfx.(*Renderer_D3D11)
	fr := gfxFont.(*FontRenderer_D3D11)

	if len(indices) == 0 {
		return nil
	}
	if fr.r == nil || fr.vs == nil || fr.ps == nil {
		return nil
	}

	batchSize := Min(MaxFontBatchSize, int32(len(indices)))
	batchVertices := make([]float32, 0, batchSize*6*4)

	if blend {
		r.EnableBlending(BlendAdd, BlendSrcAlpha, BlendOneMinusSrcAlpha)
	} else {
		r.DisableBlending()
	}
	r.EnableScissor(window[0], window[1], window[2], window[3])

	fr.cbData.TextColor = [4]float32{f.color.r, f.color.g, f.color.b, f.color.a}
	fr.cbData.PalAdd = [3]float32{f.shaderPalFX.add[0], f.shaderPalFX.add[1], f.shaderPalFX.add[2]}
	fr.cbData.PalMul = [3]float32{f.shaderPalFX.mult[0], f.shaderPalFX.mult[1], f.shaderPalFX.mult[2]}
	fr.cbData.PalGray = f.shaderPalFX.gray
	fr.cbData.PalHue = f.shaderPalFX.hue
	fr.cbData.PalNeg = int32(Btoi(f.shaderPalFX.neg))
	fr.cbData.Resolution = [2]float32{float32(f.windowWidth), float32(f.windowHeight)}
	fr.cbDirty = true

	fr.setFontPipeline()
	fr.uploadFontCB()

	alignScale := xscl
	if alignScale == 0 {
		alignScale = yscl
	}
	if align == 0 {
		x -= f.widthRunes(indices, alignScale, spacingXAdd) * 0.5
	} else if align < 0 {
		x -= f.widthRunes(indices, alignScale, spacingXAdd)
	}
	needsTransform := rxadd != 0 || !rot.IsZero()
	textureID := -1
	spacing := spacingXAdd * xscl
	renderedAny := false

	for i := range indices {
		runeIndex := indices[i]
		ch, ok := f.fontChar[runeIndex]
		if !ok {
			low := runeIndex - (runeIndex % 32)
			f.GenerateGlyphs(low, low+31)
			ch, ok = f.fontChar[runeIndex]
		}
		if !ok {
			continue
		}
		curID := ch.atlas
		if int32(len(batchVertices)/24) >= batchSize || (textureID != -1 && textureID != curID) {
			f.renderGlyphBatch(batchVertices, textureID)
			batchVertices = batchVertices[:0]
		}
		textureID = curID

		if renderedAny {
			x += spacing
		}
		xpos := x + float32(ch.ch.bearingH)*xscl
		ypos := y - float32(ch.ch.height-ch.ch.bearingV)*yscl
		w := float32(ch.ch.width) * xscl
		h := float32(ch.ch.height) * yscl

		x1, y1 := xpos+w, ypos
		x2, y2 := xpos, ypos
		x3, y3 := xpos, ypos+h
		x4, y4 := xpos+w, ypos+h
		if needsTransform {
			x1, y1, x2, y2, x3, y3, x4, y4 = transformTextQuad(
				x1, y1, x2, y2, x3, y3, x4, y4,
				rxadd, rot, projectionMode, fLength, rcx, rcy,
			)
		}
		uv := ch.ch.uv
		batchVertices = append(batchVertices,
			x1, y1, uv[2], uv[1],
			x2, y2, uv[0], uv[1],
			x3, y3, uv[0], uv[3],
			x3, y3, uv[0], uv[3],
			x4, y4, uv[2], uv[3],
			x1, y1, uv[2], uv[1],
		)
		x += float32((ch.ch.advance >> 6)) * xscl
		renderedAny = true
	}
	if len(batchVertices) > 0 {
		f.renderGlyphBatch(batchVertices, textureID)
	}
	r.DisableScissor()
	return nil
}

func (f *Font_D3D11) renderGlyphBatch(vertices []float32, atlasID int) {
	if r, ok := gfx.(*Renderer_D3D11); ok {
		defer r.invalidateBindings()
	}
	fr := gfxFont.(*FontRenderer_D3D11)
	rd := fr.r
	if rd == nil || fr.vb == nil || len(vertices) == 0 {
		return
	}
	var mapped d3dMappedSubresource
	hr, _, _ := syscall.SyscallN(rd.ctx.Vtbl.Map, rd.ctxPtr(), uintptr(fr.vb), 0,
		uintptr(d3dMapWriteDiscard), 0, uintptr(unsafe.Pointer(&mapped)))
	if !hrOK(hr) || mapped.PData == 0 {
		return
	}
	dst := unsafe.Slice((*byte)(unsafe.Pointer(mapped.PData)), len(vertices)*4)
	copy(dst, unsafe.Slice((*byte)(unsafe.Pointer(&vertices[0])), len(vertices)*4))
	syscall.SyscallN(rd.ctx.Vtbl.Unmap, rd.ctxPtr(), uintptr(fr.vb), 0)

	var srv unsafe.Pointer
	var samp unsafe.Pointer
	if atlasID >= 0 && atlasID < len(f.textures) {
		if dt, ok := f.textures[atlasID].texture.(*Texture_D3D11); ok && dt != nil {
			srv = dt.srv
			samp = dt.ensureSampler()
		}
	}
	ctx := rd.ctxPtr()
	syscall.SyscallN(rd.ctx.Vtbl.PSSetShaderResources, ctx, 0, 1, uintptr(unsafe.Pointer(&srv)))
	syscall.SyscallN(rd.ctx.Vtbl.PSSetSamplers, ctx, 0, 1, uintptr(unsafe.Pointer(&samp)))
	bs := rd.blendStateFor(rd.curBlendKey)
	if bs != nil {
		syscall.SyscallN(rd.ctx.Vtbl.OMSetBlendState, ctx, uintptr(bs), 0, 0xFFFFFFFF)
	}
	rast := rd.rasterNoSc
	if rd.scissorOn {
		rast = rd.rasterSc
	}
	if rast != nil {
		syscall.SyscallN(rd.ctx.Vtbl.RSSetState, ctx, uintptr(rast))
	}
	syscall.SyscallN(rd.ctx.Vtbl.Draw, ctx, uintptr(uint32(len(vertices)/4)), 0)
}

func (f *Font_D3D11) widthRunes(indices []rune, scale float32, spacingXAdd float32) float32 {
	if len(indices) == 0 {
		return 0
	}
	spacing := spacingXAdd * scale
	var width float32
	renderedAny := false
	for i := range indices {
		runeIndex := indices[i]
		ch, ok := f.fontChar[runeIndex]
		if !ok {
			low := runeIndex - (runeIndex % 32)
			f.GenerateGlyphs(low, low+31)
			ch, ok = f.fontChar[runeIndex]
		}
		if !ok {
			continue
		}
		if renderedAny {
			width += spacing
		}
		width += float32(ch.ch.advance>>6) * scale
		renderedAny = true
	}
	return width
}

func (f *Font_D3D11) GenerateGlyphs(low, high rune) error {
	c := freetype.NewContext()
	c.SetDPI(72)
	c.SetFont(f.ttf)
	c.SetFontSize(float64(f.scale))
	c.SetHinting(font.HintingFull)

	ttfFace := truetype.NewFace(f.ttf, &truetype.Options{
		Size:    float64(f.scale),
		DPI:     72,
		Hinting: font.HintingFull,
	})

	padding := 2

	for ch := low; ch <= high; ch++ {
		glyph := new(fontGlyphD3D)
		char := new(character)
		glyph.ch = *char

		drawGlyph := true
		gBnd, gAdv, ok := ttfFace.GlyphBounds(ch)
		if !ok {
			drawGlyph = false
			if adv, advOK := ttfFace.GlyphAdvance(ch); advOK {
				gAdv = adv
			} else {
				gAdv = 0
			}
			gBnd = f.ttf.Bounds(fixed.Int26_6(f.scale))
		}

		gh := int32((gBnd.Max.Y - gBnd.Min.Y) >> 6)
		gw := int32((gBnd.Max.X - gBnd.Min.X) >> 6)

		if gw == 0 || gh == 0 {
			gBnd = f.ttf.Bounds(fixed.Int26_6(f.scale))
			gw = int32((gBnd.Max.X - gBnd.Min.X) >> 6)
			gh = int32((gBnd.Max.Y - gBnd.Min.Y) >> 6)
			if gw == 0 || gh == 0 {
				gw = 1
				gh = 1
			}
		}

		gAscent := int(-gBnd.Min.Y) >> 6
		gdescent := int(gBnd.Max.Y) >> 6

		char.width = int(gw) + (padding * 2)
		char.height = int(gh) + (padding * 2)
		char.advance = int(gAdv)
		char.bearingV = gdescent
		char.bearingH = (int(gBnd.Min.X) >> 6) - padding

		fg := image.White
		rect := image.Rect(0, 0, char.width, char.height)
		rgba := image.NewRGBA(rect)

		px := padding - (int(gBnd.Min.X) >> 6)
		py := padding + gAscent
		pt := freetype.Pt(px, py)

		c.SetClip(rgba.Bounds())
		c.SetDst(rgba)
		c.SetSrc(fg)
		if drawGlyph {
			if _, err := c.DrawString(string(ch), pt); err != nil {
				c2 := freetype.NewContext()
				c2.SetDPI(72)
				c2.SetFont(f.ttf)
				c2.SetFontSize(float64(f.scale))
				c2.SetHinting(font.HintingNone)
				c2.SetClip(rgba.Bounds())
				c2.SetDst(rgba)
				c2.SetSrc(fg)
				if _, err := c2.DrawString(string(ch), pt); err != nil {
					return err
				}
			}
		}

		var uv [4]float32
		textureIndex := 0
		w, h := int32(rgba.Rect.Dx()), int32(rgba.Rect.Dy())
		pix := rgba.Pix
		stride := int32(rgba.Stride)

		for {
			if textureIndex >= len(f.textures) {
				f.textures = append(f.textures, CreateTextureAtlas(256, 256, 32, true))
			}
			var inserted bool
			uv, inserted = f.textures[textureIndex].AddImage(w, h, stride, pix)
			if inserted {
				break
			}
			textureIndex++
		}

		char.uv = uv
		glyph.ch = *char
		glyph.atlas = textureIndex
		f.fontChar[ch] = glyph
	}
	return nil
}

func (r *FontRenderer_D3D11) LoadTrueTypeFont(reader io.Reader, scale int32, low, high rune, dir Direction) (*Font_D3D11, error) {
	data, err := ioutil.ReadAll(reader)
	if err != nil {
		return nil, err
	}
	ttf, err := truetype.Parse(data)
	if err != nil && err.Error() == "freetype: invalid TrueType format: bad kern table length" {
		ttf, err = truetype.Parse(stripKernTable(data))
	}
	if err != nil {
		return nil, err
	}
	f := new(Font_D3D11)
	f.fontChar = make(map[rune]*fontGlyphD3D)
	f.ttf = ttf
	f.scale = scale
	f.SetColor(1.0, 1.0, 1.0, 1.0)
	f.SetPalFX(NewShaderPalFX())
	f.textures = append(f.textures, CreateTextureAtlas(256, 256, 32, true))
	err = f.GenerateGlyphs(low, high)
	if err != nil {
		return nil, err
	}
	return f, nil
}
