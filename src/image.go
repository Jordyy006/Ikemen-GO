package main

import (
	"bufio"
	"bytes"
	"encoding/binary"
	"fmt"
	"hash/fnv"
	"image"
	"image/draw"
	"image/png"
	"io"
	"math"
	"os"
	"regexp"
	"strings"
	"sync"
	"time"
	"unsafe"
)

type TransType int32

const (
	TT_none TransType = iota
	TT_add
	TT_sub
	TT_subadd
	TT_default
)

type PalFXDef struct {
	time        int32
	color       float32
	add         [3]int32
	mul         [3]int32
	sinadd      [3]int32
	sinmul      [3]int32
	sincolor    int32
	sinhue      int32
	cycletime   [4]int32
	invertall   bool
	invertblend int32
	hue         float32
	interpolate bool
	iadd        [6]int32
	imul        [6]int32
	icolor      [2]float32
	ihue        [2]float32
	itime       int32
}

func newPalFXDef() *PalFXDef {
	return &PalFXDef{
		color:  1,
		icolor: [...]float32{1, 1},
		mul:    [...]int32{256, 256, 256},
		imul:   [...]int32{256, 256, 256, 256, 256, 256},
	}
}

type PalFX struct {
	PalFXDef
	remap          []int
	allowNeg       bool // Can use negative color math
	sintime        [4]int32
	enable         bool
	ignoreAllPalFX bool // TODO: Probably expose this as a parameter
	eAllowNeg      bool
	eInvertall     bool
	eInvertblend   int32
	eAdd           [3]int32
	eMul           [3]int32
	eColor         float32
	eHue           float32
	eInterpolate   bool
	eiAdd          [3]int32
	eiMul          [3]int32
	eiColor        float32
	eiHue          float32
	eiTime         int32
}

func newPalFX() *PalFX {
	return &PalFX{}
}

func (pf *PalFX) clearWithNeg(neg bool) {
	pf.PalFXDef = *newPalFXDef()
	pf.allowNeg = neg
	for i := 0; i < len(pf.sintime); i++ {
		pf.sintime[i] = 0
	}
}

func (pf *PalFX) clear() {
	pf.clearWithNeg(false)
}

func (pf *PalFX) getSynFx(blendMode TransType, alpha [2]int32) *PalFX {
	if pf != nil && pf.ignoreAllPalFX {
		return pf
	}

	if pf == nil || !pf.enable {
		if blendMode == TT_sub && sys.allPalFX.enable {
			if pf == nil {
				pf = newPalFX()
			}
			pf.clear()
			pf.enable = true
			pf.eMul = pf.mul
			pf.eAdd = pf.add
			pf.eColor = pf.color
			pf.eHue = pf.hue
		} else {
			return sys.allPalFX
		}
	}

	if !sys.allPalFX.enable {
		return pf
	}

	synth := *pf
	synth.synthesize(sys.allPalFX, blendMode, alpha)
	return &synth
}

func (pf *PalFX) getFxPal(blendMode TransType, pal []uint32, neg bool) []uint32 {
	p := pf.getSynFx(blendMode, [2]int32{0, 0})
	if !p.enable {
		return pal
	}
	if !p.eAllowNeg {
		neg = false
	}
	var m [3]int32
	if neg {
		for i := range m {
			m[i] = (p.eMul[(i+1)%3] + p.eMul[(i+2)%3]) >> 1
		}
	} else {
		m = p.eMul
	}
	a, sub := p.eAdd, uint32(0)
	for i := range a {
		if neg {
			a[i] *= -1
		}
		su := uint32(0)
		if a[i] < 0 {
			su = uint32(-Max(-255, a[i]))
			a[i] = 0
		}
		m[i] = Clamp(m[i], 0, 255*256)
		a[i] = Min(255*256*256/Max(1, m[i]), a[i])
		sub |= su << uint(i*8)
	}
	for i, c := range pal {
		alpha := c & 0xff000000
		if p.eInvertall {
			c = ^c
		}
		ac := float32(c&0xff+c>>8&0xff+c>>16&0xff) / 3
		c = uint32(float32(c&0xff)+(ac-float32(c&0xff))*(1-p.eColor)) |
			uint32(float32(c>>8&0xff)+(ac-float32(c>>8&0xff))*(1-p.eColor))<<8 |
			uint32(float32(c>>16&0xff)+(ac-float32(c>>16&0xff))*(1-p.eColor))<<16
		tmp := ((^c&sub)<<1 + (^c^sub)&0xfefefefe) & 0x01010100
		c = (c - sub + tmp) & ^(tmp - tmp>>8)
		tmp = (c&0xff + uint32(a[0])) * uint32(m[0]) >> 8
		tmp = (tmp|uint32(-Btoi(tmp&0xff00 != 0)))&0xff |
			(((c>>8&0xff)+uint32(a[1]))*uint32(m[1])>>8)<<8
		tmp = (tmp|uint32(-Btoi(tmp&0xff0000 != 0)<<8))&0xffff |
			(((c>>16&0xff)+uint32(a[2]))*uint32(m[2])>>8)<<16
		sys.workpal[i] = tmp | uint32(-Btoi(tmp&0xff000000 != 0)<<16) |
			alpha
	}
	return sys.workpal
}

func (pf *PalFX) getFinalPalFx(blendMode TransType, alpha [2]int32) (state ShaderPalFX) {
	p := pf.getSynFx(blendMode, alpha)

	if !p.enable {
		state.neg = false
		state.gray = 0
		state.add = [3]float32{0, 0, 0}
		state.mult = [3]float32{1, 1, 1}
		state.hue = 0
		state.invblend = 0
		return
	}

	state.neg = p.eInvertall
	state.gray = 1 - p.eColor
	state.invblend = p.eInvertblend
	state.hue = p.eHue

	// Determine if we use negative color math based on blendMode
	useNeg := blendMode == TT_sub && p.eAllowNeg

	for i, v := range p.eAdd {
		state.add[i] = float32(v) / 255
		if useNeg {
			state.mult[i] = float32(p.eMul[(i+1)%3]+p.eMul[(i+2)%3]) / 512
		} else {
			state.mult[i] = float32(p.eMul[i]) / 256
		}
	}
	return
}

func (pf *PalFX) sinAdd(color *[3]int32) {
	if pf.cycletime[0] > 1 {
		st := 2 * math.Pi * float64(pf.sintime[0])
		if pf.cycletime[0] == 2 {
			st += math.Pi / 2
		}
		sin := math.Sin(st / float64(pf.cycletime[0]))
		for i := range *color {
			(*color)[i] += int32(sin * float64(pf.sinadd[i]))
		}
	}
}

func (pf *PalFX) sinMul(color *[3]int32) {
	if pf.cycletime[1] > 1 {
		st := 2 * math.Pi * float64(pf.sintime[1])
		if pf.cycletime[1] == 2 {
			st += math.Pi / 2
		}
		sin := math.Sin(st / float64(pf.cycletime[1]))
		for i := range *color {
			(*color)[i] += int32(sin * float64(pf.sinmul[i]))
		}
	}
}

func (pf *PalFX) sinColor(color *float32) {
	if pf.cycletime[2] > 1 {
		st := 2 * math.Pi * float64(pf.sintime[2])
		if pf.cycletime[2] == 2 {
			st += math.Pi / 2.0
		}
		sin := math.Sin(st / float64(pf.cycletime[2]))

		(*color) += float32(sin * (float64(pf.sincolor) / 256.0))

	}
}

func (pf *PalFX) sinHueshift(color *float32) {
	if pf.cycletime[3] > 1 {
		st := 2 * math.Pi * float64(pf.sintime[3])
		if pf.cycletime[3] == 2 {
			st += math.Pi / 2.0
		}
		sin := math.Sin(st / float64(pf.cycletime[3]))

		(*color) += float32(sin * (float64(pf.sinhue) / 512.0))

	}
}

func (pf *PalFX) interpolationUpdate() {
	if pf.eiTime < pf.itime {
		pf.eiTime++
	}
	t := float32(pf.eiTime) / float32(pf.itime)
	for i := 0; i < 3; i++ {
		pf.eiMul[i] = int32(Lerp(float32(pf.imul[i+3]), float32(pf.imul[i]), t))
		pf.eMul[i] = int32(float32(pf.eiMul[i]) * float32(pf.mul[i]) / 256)
		pf.eiAdd[i] = int32(Lerp(float32(pf.iadd[i+3]), float32(pf.iadd[i]), t))
		pf.eAdd[i] = pf.eiAdd[i] + pf.add[i]
	}
	pf.eiColor = Lerp(pf.icolor[1], pf.icolor[0], t)
	pf.eColor = pf.eiColor * pf.color
	pf.eiHue = Lerp(pf.ihue[1], pf.ihue[0], t)
	pf.eHue = pf.eiHue + pf.hue
}

// Updates the effective values. Does not step timers
// Explods need this separation because they appear at tickFrame() but their PalFX only updates at tickNextFrame()
func (pf *PalFX) refresh() {
	pf.enable = pf.time != 0
	if !pf.enable {
		return
	}

	pf.eInterpolate = pf.interpolate

	if pf.eInterpolate {
		// Calculate interpolated values
		t := float32(0)
		if pf.itime > 0 {
			t = float32(pf.eiTime) / float32(pf.itime)
		}
		for i := 0; i < 3; i++ {
			pf.eiMul[i] = int32(Lerp(float32(pf.imul[i+3]), float32(pf.imul[i]), t))
			pf.eMul[i] = int32(float32(pf.eiMul[i]) * float32(pf.mul[i]) / 256)
			pf.eiAdd[i] = int32(Lerp(float32(pf.iadd[i+3]), float32(pf.iadd[i]), t))
			pf.eAdd[i] = pf.eiAdd[i] + pf.add[i]
		}
		pf.eiColor = Lerp(pf.icolor[1], pf.icolor[0], t)
		pf.eColor = pf.eiColor * pf.color
		pf.eiHue = Lerp(pf.ihue[1], pf.ihue[0], t)
		pf.eHue = pf.eiHue + pf.hue
	} else {
		// Static values
		pf.eMul = pf.mul
		pf.eAdd = pf.add
		pf.eColor = pf.color
		pf.eHue = pf.hue
	}

	pf.eAllowNeg = pf.allowNeg
	pf.eInvertall = pf.invertall
	if pf.invertblend <= -2 && pf.eInvertall {
		pf.eInvertblend = 3
	} else {
		pf.eInvertblend = pf.invertblend
	}

	// Sin effects
	pf.sinAdd(&pf.eAdd)
	pf.sinMul(&pf.eMul)
	pf.sinColor(&pf.eColor)
	pf.sinHueshift(&pf.eHue)
}

// Only responsible for stepping the timers
func (pf *PalFX) tickTimers() {
	if !pf.enable || !sys.tickFrame() {
		return
	}
	for i := 0; i < 4; i++ {
		if pf.cycletime[i] > 0 {
			pf.sintime[i] = (pf.sintime[i] + 1) % pf.cycletime[i]
		}
	}
	if pf.eInterpolate && pf.eiTime < pf.itime {
		pf.eiTime++
	}
	if pf.time > 0 {
		pf.time--
	}
}

// The main PalFX update call
func (pf *PalFX) step() {
	pf.refresh()
	pf.tickTimers()
}

func (pf *PalFX) synthesize(pfx *PalFX, blendMode TransType, alpha [2]int32) {
	if blendMode == TT_sub {
		for i, a := range pfx.eAdd {
			pf.eAdd[i] = Clamp(pf.eAdd[i]-Abs(a), 0, 255)
			pf.eMul[i] = Clamp(pf.eMul[i]-a, 0, 255)
		}
	} else {
		for i, a := range pfx.eAdd {
			pf.eAdd[i] += a
		}
	}
	for i, m := range pfx.eMul {
		pf.eMul[i] = pf.eMul[i] * m / 256
	}

	pf.eHue += pfx.eHue
	pf.eColor *= pfx.eColor
	pf.eInvertall = pf.eInvertall != pfx.eInvertall

	if pfx.invertall {
		// Char blend inverse
		if pfx.invertblend == 1 {
			if alpha != [2]int32{0, 0} && pf.invertblend > -3 {
				pf.eInvertall = pf.invertall
			}
			switch {
			case pf.invertblend == 0:
				pf.eInvertblend = 1
			case pf.invertblend == 1:
				pf.eInvertblend = 0
			case pf.invertblend == -2:
				if pf.eInvertall {
					pf.eInvertall = false
					pf.eInvertblend = -2
				} else {
					pf.eInvertblend = 3
				}
			case pf.invertblend == 2:
				pf.eInvertall = pf.invertall
				pf.eInvertblend = -1
			case pf.invertblend == -1:
				pf.eInvertall = pf.invertall
				pf.eInvertblend = 2
			}
		}

		// Bg blend inverse
		if pf.invertblend == -3 {
			if pf.eInvertall {
				pf.eInvertblend = 3
			} else {
				pf.eInvertall = false
				pf.eInvertblend = -3
			}
		}
	}

}

// Returns a copy of the PalFX with another one stacked on top
// Used so a BG's own PalFX and a global BGPalFX can stack
func (pf *PalFX) withStacked(extra *PalFX, blendMode TransType, alpha [2]int32) *PalFX {
	// No extra. Do nothing
	if extra == nil || !extra.enable {
		return pf
	}

	var out PalFX
	if pf != nil && pf.enable {
		// Stack both
		out = *pf
		out.synthesize(extra, blendMode, alpha)
	} else {
		// Use extra only
		out = *extra
	}

	return &out
}

// Returns a copy of the PalFX with font frgba applied as a base color
// To do this perfectly correctly we'd need more shader uniforms
// However, this should still be better than making font color parameter overwrite PalFX like before
func (pf *PalFX) withStackedColor(r, g, b float32) *PalFX {
	usesColor := r != 1.0 || g != 1.0 || b != 1.0
	if !usesColor {
		return pf
	}

	var pfx *PalFX
	if pf == nil {
		// No existing PalFX: create a new one because RenderSprite expects a non-nil PalFX to apply color
		pfx = newPalFX()
	} else {
		// Create a shallow copy of the original PalFX
		tmp := *pf
		pfx = &tmp
	}

	// Force the copy to be enabled
	pfx.enable = true

	// Check status of the original PalFX
	if pf == nil || (!pf.enable && pf.time == 0) {
		// Uninitialized or disabled: set color directly from RGB
		pfx.eMul[0] = int32(256 * r)
		pfx.eMul[1] = int32(256 * g)
		pfx.eMul[2] = int32(256 * b)
		// eColor defaults to 0 in this case, resulting in grayscale
		// Set to 1 so the sprite's own colors are multiplied instead of overridden
		// https://github.com/ikemen-engine/Ikemen-GO/issues/3956
		pfx.eColor = 1
	} else {
		// Active: stack RGB on top of existing eMul
		pfx.eMul[0] = int32(float32(pf.eMul[0]) * r)
		pfx.eMul[1] = int32(float32(pf.eMul[1]) * g)
		pfx.eMul[2] = int32(float32(pf.eMul[2]) * b)
	}

	return pfx
}

type Palette struct {
	palList PaletteList
}

func newPaldata() (p *Palette) {
	p = &Palette{}
	p.palList.init()
	// Pre-allocation creates false positives when checking if a palette exists
	//for i := uint16(1); i <= uint16(sys.cfg.Config.PaletteMax); i++ {
	//	p.palList.PalTable[[...]uint16{1, i}], _ = p.palList.NewPal()
	//}
	return
}

type PaletteList struct {
	palettes      [][]uint32        // The actual (unordered) palettes
	paletteMap    []int             // Logical index to actual index mapping. For remapping
	PalTable      map[[2]uint16]int // Group/index key to original index value
	numcols       map[[2]uint16]int
	PalTex        []Texture
	duplicatePals map[int][]int
	load          func(int) []uint32 // optional on-demand palette loader (lazy preload)
}

func (pl *PaletteList) init() {
	pl.palettes = nil
	pl.paletteMap = nil
	pl.PalTable = make(map[[2]uint16]int)
	pl.numcols = make(map[[2]uint16]int)
	pl.PalTex = nil
	pl.duplicatePals = make(map[int][]int)
	pl.load = nil
}

func (pl *PaletteList) SetSource(i int, p []uint32) {
	if i < 0 {
		return
	}

	// Allocate capacity everywhere
	for len(pl.palettes) <= i {
		pl.palettes = append(pl.palettes, nil)
	}
	for len(pl.paletteMap) <= i {
		pl.paletteMap = append(pl.paletteMap, len(pl.paletteMap))
	}
	for len(pl.PalTex) <= i {
		pl.PalTex = append(pl.PalTex, nil)
	}

	// Now that all three are guaranteed, assign the data
	pl.palettes[i] = p
	pl.paletteMap[i] = i
}

func (pl *PaletteList) NewPal() (i int, p []uint32) {
	i, p = len(pl.palettes), make([]uint32, 256)
	pl.SetSource(i, p)
	return
}

func (pl *PaletteList) Get(i int) []uint32 {
	if len(pl.paletteMap) == 0 {
		return nil
	}
	if i < 0 || i >= len(pl.paletteMap) {
		i = 0
	}
	idx := pl.paletteMap[i]
	if pl.palettes[idx] == nil && pl.load != nil {
		pl.load(idx)
	}
	return pl.palettes[idx]
}

func (pl *PaletteList) Remap(source int, destination int) {
	pl.paletteMap[source] = destination
}

func (pl *PaletteList) ResetRemap() {
	for i := range pl.paletteMap {
		pl.paletteMap[i] = i
	}
}

func (pl *PaletteList) GetPalMap() []int {
	pm := make([]int, len(pl.paletteMap))
	copy(pm, pl.paletteMap)
	return pm
}

func (pl *PaletteList) SwapPalMap(palMap *[]int) bool {
	if len(*palMap) != len(pl.paletteMap) {
		return false
	}
	*palMap, pl.paletteMap = pl.paletteMap, *palMap
	return true
}

// Returns the real index of a selectable palette
// For instance if palette 3 is requested, it checks palette 1,3's location and returns that index
func (pl *PaletteList) SelectablePalIndex(palNum int) int {
	if palNum < 1 || palNum > sys.cfg.Config.PaletteMax {
		return 0 // Fallback
	}
	key := [2]uint16{1, uint16(palNum)}
	palIdx, ok := pl.PalTable[key]
	if !ok {
		return 0
	}
	return palIdx
}

// Convert palette color slice into the format used in textures
func Pal32ToBytes(pal []uint32) []byte {
	if len(pal) == 0 {
		return nil
	}

	// Fast path if palette is already 256 colors
	if len(pal) == 256 {
		return unsafe.Slice((*byte)(unsafe.Pointer(&pal[0])), 1024)
	}

	// Otherwise add padding because the GPU expects 256 colors
	// Extra colors will just be invisible because of the 0 alpha
	padded := make([]uint32, 256)
	copy(padded, pal)

	return unsafe.Slice((*byte)(unsafe.Pointer(&padded[0])), 1024)
}

func NewTextureFromPalette(pal []uint32) Texture {
	tx := gfx.newPaletteTexture()

	// Safely handle invalid palettes
	if len(pal) == 0 {
		LogMessage("Invalid palette texture. Defaulting to none")
		tx.SetData(nil)
	} else {
		tx.SetData(Pal32ToBytes(pal))
	}

	return tx
}

func readActPalette(filename string) ([]uint32, error) {
	f, err := OpenFile(filename)
	if err != nil {
		return nil, err
	}
	defer func() {
		chk(f.Close())
	}()

	// Standard size is 256 colors * 3 bytes = 768 bytes
	const actSize = 768
	data := make([]byte, actSize)

	// Read as much as possible
	// If file is smaller, we just process what we got
	n, err := io.ReadFull(f, data)
	if err != nil && err != io.ErrUnexpectedEOF && err != io.EOF {
		return nil, err
	}

	// Always return a 256-color palette
	pal := make([]uint32, 256)

	// Process bytes sequentially, but assign them in reverse order
	count := n / 3
	for i := 0; i < count; i++ {
		offset := i * 3
		r := data[offset]
		g := data[offset+1]
		b := data[offset+2]

		// Calculate reverse index
		destIdx := 255 - i
		if destIdx < 0 {
			break
		}

		var alpha byte = 255
		if destIdx == 0 {
			alpha = 0 // Index 0 is transparent
		}

		pal[destIdx] = uint32(alpha)<<24 | uint32(b)<<16 | uint32(g)<<8 | uint32(r)
	}

	return pal, nil
}

type Sprite struct {
	Pal          []uint32
	Tex          Texture
	Group        uint16 // Group index: valid range 0–65535
	Number       uint16 // Sprite index: valid range 0–65535
	Size         [2]uint16
	Offset       [2]int16
	palidx       int
	rle          int
	coldepth     byte
	palHash      palTexKey // content hash of palette used for PalTex (no 1 KB copy per sprite)
	PalTex       Texture
	pending      func(*Sprite) // deferred decode + GPU upload for preloaded sprites
	lazy         bool
	srcFile      string
	srcChar      bool
	sffv1BasePal bool // SFFv1 sprite palette duplicates the base palette
}

func (s *Sprite) isBlank() bool {
	if s.pending != nil {
		s.ensureTex()
	}
	return s.Tex == nil || s.Size[0] == 0 || s.Size[1] == 0
}

func newSprite() *Sprite {
	return &Sprite{palidx: -1}
}

/*
	func loadFromSff(filename string, g, n int16) (*Sprite, error) {
		s := newSprite()
		f, err := os.Open(filename)
		if err != nil {
			return nil, err
		}
		defer func() { chk(f.Close()) }()
		h := &SffHeader{}
		var lofs, tofs uint32
		if err := h.Read(f, &lofs, &tofs); err != nil {
			return nil, err
		}
		var shofs, xofs, size uint32 = h.FirstSpriteHeaderOffset, 0, 0
		var indexOfPrevious uint16
		pl := &PaletteList{}
		pl.init()
		foo := func() error {
			switch h.Version[0] {
			case 1:
				if err := s.readHeader(f, &xofs, &size, &indexOfPrevious); err != nil {
					return err
				}
			case 2:
				if err := s.readHeaderV2(f, &xofs, &size,
					lofs, tofs, &indexOfPrevious); err != nil {
					return err
				}
			}
			return nil
		}
		var dummy *Sprite
		var newSubHeaderOffset []uint32
		newSubHeaderOffset = append(newSubHeaderOffset, shofs)
		i := 0
		for ; i < int(h.NumberOfSprites); i++ {
			newSubHeaderOffset = append(newSubHeaderOffset, shofs)
			f.Seek(int64(shofs), 0)
			if err := foo(); err != nil {
				return nil, err
			}
			if s.palidx < 0 || s.Group == g && s.Number == n {
				ip := len(newSubHeaderOffset)
				for size == 0 {
					if int(indexOfPrevious) >= ip {
						return nil, Error("link is invalid")
					}
					ip = int(indexOfPrevious)
					if h.Version[0] == 1 {
						shofs = newSubHeaderOffset[ip]
					} else {
						shofs = h.FirstSpriteHeaderOffset + uint32(ip)*28
					}
					f.Seek(int64(shofs), 0)
					if err := foo(); err != nil {
						return nil, err
					}
				}
				switch h.Version[0] {
				case 1:
					if err := s.read(f, h, int64(shofs+32), size, xofs, dummy,
						pl, false); err != nil {
						return nil, err
					}
				case 2:
					if err := s.readV2(f, int64(xofs), size); err != nil {
						return nil, err
					}
				}
				if s.Group == g && s.Number == n {
					break
				}
				dummy = &Sprite{palidx: s.palidx}
			}
			if h.Version[0] == 1 {
				shofs = xofs
			} else {
				shofs += 28
			}
		}
		if i == int(h.NumberOfSprites) {
			return nil, Error(fmt.Sprintf("Sprite not found: %v, %v", g, n))
		}
		if h.Version[0] == 1 {
			s.Pal = pl.Get(s.palidx)
			s.palidx = -1
			return s, nil
		}
		if s.coldepth <= 8 {
			read := func(x interface{}) error {
				return binary.Read(f, binary.LittleEndian, x)
			}
			size = 0
			indexOfPrevious = uint16(s.palidx)
			ip := indexOfPrevious + 1
			for size == 0 && ip != indexOfPrevious {
				ip = indexOfPrevious
				shofs = h.FirstPaletteHeaderOffset + uint32(ip)*16
				f.Seek(int64(shofs)+6, 0)
				if err := read(&indexOfPrevious); err != nil {
					return nil, err
				}
				if err := read(&xofs); err != nil {
					return nil, err
				}
				if err := read(&size); err != nil {
					return nil, err
				}
			}
			f.Seek(int64(lofs+xofs), 0)
			s.Pal = make([]uint32, 256)
			var rgba [4]byte
			for i := 0; i < int(size)/4 && i < len(s.Pal); i++ {
				if err := read(rgba[:]); err != nil {
					return nil, err
				}
				if h.Version[2] == 0 {
					rgba[3] = 255
				}
				s.Pal[i] = uint32(rgba[3])<<24 | uint32(rgba[2])<<16 | uint32(rgba[1])<<8 | uint32(rgba[0])
			}
			s.palidx = -1
		}
		return s, nil
	}
*/

func (s *Sprite) shareCopy(src *Sprite) {
	s.Pal = src.Pal
	s.Size = src.Size

	// Copy palette index if it's not defined yet
	if s.palidx < 0 {
		s.palidx = src.palidx
	}
	s.coldepth = src.coldepth
	s.lazy = src.lazy
	s.srcFile = src.srcFile
	s.srcChar = src.srcChar
	if src.lazy {
		// Share the source's texture instead of decoding the same linked
		// sprite twice for every character that references it.
		s.pending = func(dst *Sprite) {
			src.ensureTex()
			dst.Tex = src.Tex
		}
	} else {
		// We must defer copying the texture during the main thread
		// Otherwise we can end up copying a nil texture over the good one or other race condition bugs
		sys.mainThreadTask <- func() {
			s.Tex = src.Tex
		}
	}

	//s.paltemp = src.paltemp
	//s.PalTex = src.PalTex
}

// Returns the raw palette colors
func (s *Sprite) GetPal(pl *PaletteList) []uint32 {
	if len(s.Pal) > 0 || s.coldepth > 8 {
		// Use the sprite's own palette
		return s.Pal
	}
	// Fetch from the global palette list
	return pl.Get(int(s.palidx))
}

// Returns the sprite's original palette texture from the global list
func (s *Sprite) GetPalTex(pl *PaletteList) Texture {
	// If true color or no palettes exist, return nothing
	if s.coldepth > 8 || len(pl.paletteMap) == 0 {
		return nil
	}

	// Determine which logical palette index to use
	idx := int(s.palidx)

	// Fallback to first palette if out of bounds
	if idx < 0 || idx >= len(pl.paletteMap) {
		idx = 0
	}

	// Get the internal index into the texture array
	mapIdx := pl.paletteMap[idx]

	// Check if the texture actually exists
	if mapIdx < 0 || mapIdx >= len(pl.PalTex) {
		return nil
	}

	return pl.PalTex[mapIdx]
}

// ensureTex decodes and uploads a preloaded sprite on first use. Compressed
// source bytes stay in RAM until then, so characters that are never displayed
// never allocate GPU textures. Once uploaded, the texture is kept.
func (s *Sprite) ensureTex() {
	if s.pending == nil {
		return
	}
	fn := s.pending
	s.pending = nil
	t0 := time.Now()
	fn(s)
	if slowLogEnabled {
		if d := time.Since(t0); d > 10*time.Millisecond {
			LogMessage("[slow] sprite decode %s %d,%d %dms", s.srcFile, s.Group, s.Number, d.Milliseconds())
		}
	}
	if s.Tex != nil && s.srcFile != "" {
		if tx := sharedSpriteTex(s.srcFile, s.srcChar, s.Group, s.Number, s.Tex); tx != nil {
			s.Tex = tx
		}
	}
}

const maxSharedSpriteTex = 4096

type spriteTexKey struct {
	file   string
	char   bool
	group  uint16
	number uint16
}

var (
	spriteTexMu    sync.Mutex
	spriteTexRing  [maxSharedSpriteTex]spriteTexKey
	spriteTexCount int
	spriteTexNext  int
	spriteTexMap   = make(map[spriteTexKey]Texture, maxSharedSpriteTex)
)

// sharedSpriteTex deduplicates GPU textures for characters that share the
// same SFF file. Returns an existing texture when present, otherwise stores
// tx and returns nil.
func sharedSpriteTex(file string, char bool, g, n uint16, tx Texture) Texture {
	k := spriteTexKey{file: file, char: char, group: g, number: n}
	spriteTexMu.Lock()
	defer spriteTexMu.Unlock()
	if old, ok := spriteTexMap[k]; ok {
		return old
	}
	if spriteTexCount == maxSharedSpriteTex {
		delete(spriteTexMap, spriteTexRing[spriteTexNext])
	} else {
		spriteTexCount++
	}
	spriteTexRing[spriteTexNext] = k
	spriteTexNext = (spriteTexNext + 1) % maxSharedSpriteTex
	spriteTexMap[k] = tx
	return nil
}

func (s *Sprite) SetPxl(px []byte) {
	if len(px) == 0 {
		return
	}
	if int64(len(px)) != int64(s.Size[0])*int64(s.Size[1]) {
		return
	}
	sys.queuePixelTask(func() {
		s.Tex = gfx.newTexture(int32(s.Size[0]), int32(s.Size[1]), 8, false)
		s.Tex.SetData(px)
	})
}

func (s *Sprite) SetRaw(data []byte, sprWidth int32, sprHeight int32, sprDepth int32) {
	if sprDepth == 32 {
		// Normalize fully transparent RGBA pixels to prevent their RGB values from bleeding into visible pixels
		for i := 0; i+3 < len(data); i += 4 {
			if data[i+3] == 0 {
				data[i] = 0
				data[i+1] = 0
				data[i+2] = 0
			}
		}
	}
	sys.queuePixelTask(func() {
		s.Tex = gfx.newTexture(sprWidth, sprHeight, sprDepth, sys.cfg.Video.RGBSpriteBilinearFilter)
		s.Tex.SetData(data)
	})
}

func (s *Sprite) readHeader(r io.Reader, ofs, size *uint32, link *uint16) error {
	read := func(x interface{}) error {
		return binary.Read(r, binary.LittleEndian, x)
	}
	if err := read(ofs); err != nil {
		return err
	}
	if err := read(size); err != nil {
		return err
	}
	if err := read(s.Offset[:]); err != nil {
		return err
	}
	if err := read(&s.Group); err != nil {
		return err
	}
	if err := read(&s.Number); err != nil {
		return err
	}
	if err := read(link); err != nil {
		return err
	}
	return nil
}

func (s *Sprite) readPcxHeader(r io.ReadSeeker, offset int64) error {
	if _, err := r.Seek(offset, io.SeekStart); err != nil {
		return fmt.Errorf("readPcxHeader seek error: %w", err)
	}
	read := func(rd io.Reader, x interface{}) error { // Helper takes io.Reader
		return binary.Read(rd, binary.LittleEndian, x)
	}
	var dummy uint16
	if err := read(r, &dummy); err != nil {
		return err
	}
	var encoding, bpp byte
	if err := read(r, &encoding); err != nil {
		return err
	}
	if err := read(r, &bpp); err != nil {
		return err
	}
	if bpp != 8 {
		return Error(fmt.Sprintf("Invalid PCX color depth: expected 8-bit, got %v", bpp))
	}
	var rect [4]uint16
	if err := read(r, rect[:]); err != nil {
		return err
	}
	if _, err := r.Seek(offset+66, io.SeekStart); err != nil { // Use r.Seek
		return fmt.Errorf("readPcxHeader seek to bpl error: %w", err)
	}
	var bpl uint16
	if err := read(r, &bpl); err != nil {
		return err
	}
	s.Size[0] = rect[2] - rect[0] + 1
	s.Size[1] = rect[3] - rect[1] + 1
	if encoding == 1 {
		s.rle = int(bpl)
	} else {
		s.rle = 0
	}
	return nil
}

func (s *Sprite) RlePcxDecode(rle []byte) (p []byte) {
	if len(rle) == 0 || s.rle <= 0 {
		return rle
	}
	p = make([]byte, int(s.Size[0])*int(s.Size[1]))
	i, j, k, w := 0, 0, 0, int(s.Size[0])
	for j < len(p) {
		n, d := 1, rle[i]
		if i < len(rle)-1 {
			i++
		}
		if d >= 0xc0 {
			n = int(d & 0x3f)
			d = rle[i]
			if i < len(rle)-1 {
				i++
			}
		}
		for ; n > 0; n-- {
			if k < w && j < len(p) {
				p[j] = d
				j++
			}
			k++
			if k == s.rle {
				k = 0
				n = 1
			}
		}
	}
	s.rle = 0
	return
}

func (s *Sprite) read(f io.ReadSeeker, sh *SffHeader, offset int64, datasize uint32,
	nextSubheader uint32, prev *Sprite, pl *PaletteList, isCharFirstSprite bool) error {

	read := func(x interface{}) error {
		return binary.Read(f, binary.LittleEndian, x)
	}
	var ps byte
	if err := read(&ps); err != nil {
		return err
	}
	paletteSame := ps != 0 && prev != nil
	if err := s.readPcxHeader(f, offset); err != nil {
		return err
	}
	pcxDataStart := offset + 128

	var px []byte
	var paletteOffset int64

	if isCharFirstSprite {
		// Preserve legacy SFFv1 handling for the character's 0,0 sprite
		if int64(nextSubheader) > offset {
			datasize = nextSubheader - uint32(offset)
		}

		rleSize := int64(datasize) - 128
		if rleSize < 0 {
			rleSize = 0
		}

		px = make([]byte, rleSize)
		f.Seek(pcxDataStart, io.SeekStart)

		if err := read(px); err != nil {
			return err
		}

		paletteOffset = offset + int64(datasize) - 768
	} else {
		// Use the padding-safe handling for regular SFFv1 sprites
		var blockEnd int64
		if int64(nextSubheader) > offset {
			blockEnd = int64(nextSubheader)
		} else {
			blockEnd = offset + int64(datasize)
		}

		if paletteSame {
			paletteOffset = blockEnd
		} else {
			var b [1]byte
			paletteOffset = -1

			for pos := blockEnd - 769; pos >= pcxDataStart; pos-- {
				f.Seek(pos, io.SeekStart)

				if _, err := f.Read(b[:]); err != nil {
					return err
				}

				if b[0] == 0x0C {
					paletteOffset = pos
					break
				}
			}

			if paletteOffset < 0 {
				paletteOffset = blockEnd - 769
			}
		}

		rleSize := paletteOffset - pcxDataStart
		if rleSize < 0 {
			rleSize = 0
		}

		px = make([]byte, rleSize)
		f.Seek(pcxDataStart, io.SeekStart)

		if err := read(px); err != nil {
			return err
		}
	}

	if paletteSame {
		s.palidx = prev.palidx
		if s.palidx < 0 {
			s.palidx, _ = pl.NewPal()
		}
	} else {
		var pal []uint32
		s.palidx, pal = pl.NewPal()
		f.Seek(paletteOffset, io.SeekStart)
		// The regular path finds the 0x0C marker, while the legacy
		// character path points directly at the palette
		if !isCharFirstSprite {
			f.Seek(1, io.SeekCurrent)
		}
		var rgb [3]byte
		for i := range pal {
			if err := read(rgb[:]); err != nil {
				return err
			}
			var alpha byte = 255
			if i == 0 {
				alpha = 0
			}
			pal[i] = uint32(alpha)<<24 | uint32(rgb[2])<<16 | uint32(rgb[1])<<8 | uint32(rgb[0])
		}
	}
	if s.lazy {
		// Keep the compressed PCX/RLE bytes instead of decoded pixels + GPU texture.
		s.pending = func(dst *Sprite) {
			dst.SetPxl(dst.RlePcxDecode(px))
		}
		return nil
	}
	s.SetPxl(s.RlePcxDecode(px))
	return nil
}

func (s *Sprite) readHeaderV2(r io.Reader, ofs *uint32, size *uint32,
	lofs uint32, tofs uint32, link *uint16) error {
	read := func(x interface{}) error {
		return binary.Read(r, binary.LittleEndian, x)
	}
	if err := read(&s.Group); err != nil {
		return err
	}
	if err := read(&s.Number); err != nil {
		return err
	}
	if err := read(s.Size[:]); err != nil {
		return err
	}
	if err := read(s.Offset[:]); err != nil {
		return err
	}
	if err := read(link); err != nil {
		return err
	}
	var format byte
	if err := read(&format); err != nil {
		return err
	}
	s.rle = -int(format)
	if err := read(&s.coldepth); err != nil {
		return err
	}
	if err := read(ofs); err != nil {
		return err
	}
	if err := read(size); err != nil {
		return err
	}
	var tmp uint16
	if err := read(&tmp); err != nil {
		return err
	}
	s.palidx = int(tmp)
	if err := read(&tmp); err != nil {
		return err
	}
	if tmp&1 == 0 {
		*ofs += lofs
	} else {
		*ofs += tofs
	}
	return nil
}

// parseHeaderV2Bytes decodes one 28-byte SFFv2 sprite subheader straight from
// a slice, avoiding the bytes.Reader + reflection overhead of readHeaderV2 on
// the bulk header table.
func (s *Sprite) parseHeaderV2Bytes(b []byte, ofs *uint32, size *uint32,
	lofs uint32, tofs uint32, link *uint16) error {
	if len(b) < 28 {
		return io.ErrUnexpectedEOF
	}
	le := binary.LittleEndian
	s.Group = le.Uint16(b[0:2])
	s.Number = le.Uint16(b[2:4])
	s.Size[0] = le.Uint16(b[4:6])
	s.Size[1] = le.Uint16(b[6:8])
	s.Offset[0] = int16(le.Uint16(b[8:10]))
	s.Offset[1] = int16(le.Uint16(b[10:12]))
	*link = le.Uint16(b[12:14])
	s.rle = -int(b[14])
	s.coldepth = b[15]
	*ofs = le.Uint32(b[16:20])
	*size = le.Uint32(b[20:24])
	s.palidx = int(le.Uint16(b[24:26]))
	if le.Uint16(b[26:28])&1 == 0 {
		*ofs += lofs
	} else {
		*ofs += tofs
	}
	return nil
}

func (s *Sprite) Rle8Decode(rle []byte) (p []byte) {
	if len(rle) == 0 {
		return rle
	}
	p = make([]byte, int(s.Size[0])*int(s.Size[1]))
	i, j := 0, 0
	for j < len(p) {
		n, d := 1, rle[i]
		if i < len(rle)-1 {
			i++
		}
		if d&0xc0 == 0x40 {
			n = int(d & 0x3f)
			d = rle[i]
			if i < len(rle)-1 {
				i++
			}
		}
		for ; n > 0; n-- {
			if j < len(p) {
				p[j] = d
				j++
			}
		}
	}
	return
}

func (s *Sprite) Rle5Decode(rle []byte) (p []byte) {
	if len(rle) == 0 {
		return rle
	}
	p = make([]byte, int(s.Size[0])*int(s.Size[1]))
	i, j := 0, 0
	for j < len(p) {
		rl := int(rle[i])
		if i < len(rle)-1 {
			i++
		}
		dl := int(rle[i] & 0x7f)
		c := byte(0)
		if rle[i]>>7 != 0 {
			if i < len(rle)-1 {
				i++
			}
			c = rle[i]
		}
		if i < len(rle)-1 {
			i++
		}
		for {
			if j < len(p) {
				p[j] = c
				j++
			}
			rl--
			if rl < 0 {
				dl--
				if dl < 0 {
					break
				}
				c = rle[i] & 0x1f
				rl = int(rle[i] >> 5)
				if i < len(rle)-1 {
					i++
				}
			}
		}
	}
	return
}

func (s *Sprite) Lz5Decode(rle []byte) (p []byte) {
	if len(rle) == 0 {
		return rle
	}
	p = make([]byte, int(s.Size[0])*int(s.Size[1]))
	i, j, n := 0, 0, 0
	ct, cts, rb, rbc := rle[i], uint(0), byte(0), uint(0)
	if i < len(rle)-1 {
		i++
	}
	for j < len(p) {
		d := int(rle[i])
		if i < len(rle)-1 {
			i++
		}
		if ct&byte(1<<cts) != 0 {
			if d&0x3f == 0 {
				d = (d<<2 | int(rle[i])) + 1
				if i < len(rle)-1 {
					i++
				}
				n = int(rle[i]) + 2
				if i < len(rle)-1 {
					i++
				}
			} else {
				rb |= byte(d & 0xc0 >> rbc)
				rbc += 2
				n = int(d & 0x3f)
				if rbc < 8 {
					d = int(rle[i]) + 1
					if i < len(rle)-1 {
						i++
					}
				} else {
					d = int(rb) + 1
					rb, rbc = 0, 0
				}
			}
			for {
				if j < len(p) {
					p[j] = p[j-d]
					j++
				}
				n--
				if n < 0 {
					break
				}
			}
		} else {
			if d&0xe0 == 0 {
				n = int(rle[i]) + 8
				if i < len(rle)-1 {
					i++
				}
			} else {
				n = d >> 5
				d &= 0x1f
			}
			for ; n > 0; n-- {
				if j < len(p) {
					p[j] = byte(d)
					j++
				}
			}
		}
		cts++
		if cts >= 8 {
			ct, cts = rle[i], 0
			if i < len(rle)-1 {
				i++
			}
		}
	}
	return
}

func (s *Sprite) readV2(f io.ReadSeeker, offset int64, datasize uint32) error {
	var px []byte
	var isRaw bool = false

	if s.rle > 0 {
		return nil

	} else if s.rle == 0 {
		f.Seek(offset, 0)
		px = make([]uint8, datasize)
		if _, err := io.ReadFull(f, px); err != nil {
			return err
		}

		switch s.coldepth {
		case 8:
			// Do nothing, px is already in the expected format
		case 24, 32:
			isRaw = true
		default:
			return Error("Unknown color depth")
		}
		if s.lazy {
			depth := int32(s.coldepth)
			w, h := int32(s.Size[0]), int32(s.Size[1])
			s.pending = func(dst *Sprite) {
				if isRaw {
					dst.SetRaw(px, w, h, depth)
				} else {
					dst.SetPxl(px)
				}
			}
			return nil
		}
		if isRaw {
			s.SetRaw(px, int32(s.Size[0]), int32(s.Size[1]), int32(s.coldepth))
		}

	} else {
		f.Seek(offset+4, 0)
		format := -s.rle

		var rect image.Rectangle

		if 2 <= format && format <= 4 {
			if datasize < 4 {
				datasize = 4
			}
			px = make([]byte, datasize-4)
			if _, err := io.ReadFull(f, px); err != nil {
				return err
			}
			if s.lazy {
				s.pending = func(dst *Sprite) {
					var decoded []byte
					switch format {
					case 2:
						decoded = dst.Rle8Decode(px)
					case 3:
						decoded = dst.Rle5Decode(px)
					case 4:
						decoded = dst.Lz5Decode(px)
					}
					dst.SetPxl(decoded)
				}
				return nil
			}
		} else if s.lazy && (format == 10 || format == 11 || format == 12) {
			// Keep the compressed PNG bytes until the sprite is first drawn.
			n := int64(datasize)
			if n > 4 {
				n -= 4
			}
			pngData := make([]byte, n)
			if _, err := io.ReadFull(f, pngData); err != nil {
				return err
			}
			s.pending = func(dst *Sprite) {
				img, err := png.Decode(bytes.NewReader(pngData))
				if err != nil {
					return
				}
				if format == 10 {
					if pi, ok := img.(*image.Paletted); ok {
						dst.SetPxl(pi.Pix)
					}
					return
				}
				r := img.Bounds()
				out, ok := img.(*image.RGBA)
				if !ok {
					out = image.NewRGBA(r)
					draw.Draw(out, r, img, r.Min, draw.Src)
				}
				dst.SetRaw(out.Pix, int32(r.Max.X-r.Min.X), int32(r.Max.Y-r.Min.Y), 32)
			}
			return nil
		}

		switch format {
		case 2:
			px = s.Rle8Decode(px)
		case 3:
			px = s.Rle5Decode(px)
		case 4:
			px = s.Lz5Decode(px)
		case 10:
			img, err := png.Decode(f)
			if err != nil {
				return err
			}
			pi, ok := img.(*image.Paletted)
			if ok {
				px = pi.Pix
			}
		case 11, 12:
			isRaw = true

			// Decode PNG image to RGBA
			img, err := png.Decode(f)
			if err != nil {
				return err
			}

			rect = img.Bounds()
			rgba, ok := img.(*image.RGBA)

			if !ok {
				rgba = image.NewRGBA(rect)
				draw.Draw(rgba, rect, img, rect.Min, draw.Src)
			}
			s.SetRaw(rgba.Pix, int32(rect.Max.X-rect.Min.X), int32(rect.Max.Y-rect.Min.Y), 32)
		default:
			return Error("Unknown format")
		}
	}

	if !isRaw {
		s.SetPxl(px)
	}
	return nil
}

// Palette textures are shared across sprites with identical palettes. A
// bounded ring keeps this cache from growing during long sessions; evicted
// textures are released by the renderer's finalizer.
const maxSharedPalTex = 2048

type palTexKey struct {
	fwd, rev uint64
	n        int
}

type palTexCacheEntry struct {
	key palTexKey
	tex Texture
}

var (
	palTexMu    sync.Mutex
	palTexRing  [maxSharedPalTex]palTexCacheEntry
	palTexCount int
	palTexNext  int
	palTexMap   = make(map[palTexKey]Texture, maxSharedPalTex)
)

func paletteHash(pal []uint32) palTexKey {
	var k palTexKey
	k.n = len(pal)
	h1 := fnv.New64a()
	h2 := fnv.New64a()
	var b [4]byte
	for _, c := range pal {
		binary.LittleEndian.PutUint32(b[:], c)
		_, _ = h1.Write(b[:])
	}
	for i := len(pal) - 1; i >= 0; i-- {
		binary.LittleEndian.PutUint32(b[:], pal[i])
		_, _ = h2.Write(b[:])
	}
	k.fwd, k.rev = h1.Sum64(), h2.Sum64()
	return k
}

func sharedPalTex(pal []uint32, create func() Texture) Texture {
	return sharedPalTexWithKey(paletteHash(pal), create)
}

func sharedPalTexWithKey(k palTexKey, create func() Texture) Texture {
	palTexMu.Lock()
	defer palTexMu.Unlock()
	if tx, ok := palTexMap[k]; ok {
		return tx
	}
	tx := create()
	if tx == nil {
		return nil
	}
	if palTexCount == maxSharedPalTex {
		old := palTexRing[palTexNext]
		delete(palTexMap, old.key)
		palTexRing[palTexNext] = palTexCacheEntry{key: k, tex: tx}
		palTexNext = (palTexNext + 1) % maxSharedPalTex
	} else {
		palTexRing[palTexNext] = palTexCacheEntry{key: k, tex: tx}
		palTexNext = (palTexNext + 1) % maxSharedPalTex
		palTexCount++
	}
	palTexMap[k] = tx
	return tx
}

// Update the cached palette for the sprite then return it
// Next time the sprite is drawn, it will only need a new texture if the reference changed
// This should always be called when updating a PalTex
func (s *Sprite) CachePalTex(pal []uint32) Texture {
	if len(pal) == 0 {
		return nil
	}
	k := paletteHash(pal)
	if s.PalTex == nil || s.palHash != k {
		// Shared textures are immutable: when a palette changes we look up
		// (or create) the texture for the new palette instead of mutating it.
		s.PalTex = sharedPalTexWithKey(k, func() Texture { return NewTextureFromPalette(pal) })
		s.palHash = k
	}
	return s.PalTex
}

func (s *Sprite) Draw(x, y, xscale, yscale float32, rxadd float32, rot Rotation, projectionMode int32, fLength float32, fx *PalFX, window *[4]int32) {
	x += float32(sys.gameWidth-320)/2 - xscale*float32(s.Offset[0])
	y += float32(sys.gameHeight-240) - yscale*float32(s.Offset[1])
	var rcx, rcy float32

	if rot.IsZero() {
		if xscale < 0 {
			x *= -1
		}
		if yscale < 0 {
			y *= -1
		}
		rcx, rcy = rcx*sys.widthScale, 0
	} else {
		rcx, rcy = (x+rcx)*sys.widthScale, y*sys.heightScale
		x, y = Abs(xscale)*float32(s.Offset[0]), Abs(yscale)*float32(s.Offset[1])
	}

	s.ensureTex()
	rp := RenderParams{
		tex:            s.Tex,
		paltex:         s.PalTex,
		size:           s.Size,
		x:              -x * sys.widthScale,
		y:              -y * sys.heightScale,
		tile:           notiling,
		xts:            xscale * sys.widthScale,
		xbs:            xscale * sys.widthScale,
		ys:             yscale * sys.heightScale,
		vs:             1,
		rxadd:          rxadd,
		xas:            1,
		yas:            1,
		rot:            rot,
		tint:           0,
		blendMode:      TT_add,
		blendAlpha:     [2]int32{int32(255 * sys.brightness), 0},
		mask:           0,
		pfx:            fx,
		window:         window,
		rcx:            rcx,
		rcy:            rcy,
		projectionMode: projectionMode,
		fLength:        fLength,
		xOffset:        -xscale * float32(s.Offset[0]),
		yOffset:        -yscale * float32(s.Offset[1]),
	}
	RenderSprite(rp)
}

type SffHeader struct {
	Version                  [4]byte // verhi, verlo1, verlo2, verlo3
	FirstSpriteHeaderOffset  uint32
	FirstPaletteHeaderOffset uint32
	NumberOfSprites          uint32
	NumberOfPalettes         uint32
}

func (sh *SffHeader) Read(r io.Reader, lofs *uint32, tofs *uint32) error {
	buf := make([]byte, 12)
	n, err := r.Read(buf)
	if err != nil {
		return err
	}
	// Read signature
	if string(buf[:n]) != "ElecbyteSpr\x00" {
		return Error("Unrecognized SFF file, invalid header")
	}

	read := func(x interface{}) error {
		return binary.Read(r, binary.LittleEndian, x)
	}

	// Read verlo3
	if err := read(&sh.Version[3]); err != nil {
		return err
	}
	// Read verlo2
	if err := read(&sh.Version[2]); err != nil {
		return err
	}
	// Read verlo1
	if err := read(&sh.Version[1]); err != nil {
		return err
	}
	// Read verhi
	if err := read(&sh.Version[0]); err != nil {
		return err
	}

	var dummy uint32
	if err := read(&dummy); err != nil {
		return err
	}

	switch sh.Version[0] {
	case 1:
		sh.FirstPaletteHeaderOffset, sh.NumberOfPalettes = 0, 0
		if err := read(&sh.NumberOfSprites); err != nil {
			return err
		}
		if err := read(&sh.FirstSpriteHeaderOffset); err != nil {
			return err
		}
		if err := read(&dummy); err != nil {
			return err
		}
	case 2:
		for i := 0; i < 4; i++ {
			if err := read(&dummy); err != nil {
				return err
			}
		}
		if err := read(&sh.FirstSpriteHeaderOffset); err != nil {
			return err
		}
		if err := read(&sh.NumberOfSprites); err != nil {
			return err
		}
		if err := read(&sh.FirstPaletteHeaderOffset); err != nil {
			return err
		}
		if err := read(&sh.NumberOfPalettes); err != nil {
			return err
		}
		if err := read(lofs); err != nil {
			return err
		}
		if err := read(&dummy); err != nil {
			return err
		}
		if err := read(tofs); err != nil {
			return err
		}
	default:
		return Error("Unrecognized SFF version")
	}

	return nil
}

type Sff struct {
	header       SffHeader
	sprites      map[[2]uint16]*Sprite
	palList      PaletteList
	filename     string
	debugMissing map[[2]uint16]bool // Sprites not found by animations
	palHeaders   []sffPalEntry      // compact on-demand palette index (preloadSff)
	palPhys      []int              // logical palette index -> physical index
	palLofs      uint32
	palMu        sync.Mutex
}

type sffPalEntry struct {
	ofs, size uint32
	link      uint16
}

func newSff() (s *Sff) {
	s = &Sff{sprites: make(map[[2]uint16]*Sprite)}
	s.palList.init()
	// Pre-allocation creates false positives when checking if a palette exists
	//for i := uint16(1); i <= uint16(sys.cfg.Config.PaletteMax); i++ {
	//	s.palList.PalTable[[...]uint16{1, i}], _ = s.palList.NewPal()
	//}
	return
}

// Find an already loaded SFF we can borrow. Replaces SFF caching
func findActiveSff(filename string) *Sff {
	// This would be clean, but it'd make multiple instances of the same character all do a full SFF reload
	//if sys.reloadFlg {
	//	return nil
	//}

	// Scan characters
	for i := range sys.cgi {
		if sys.cgi[i].sff != nil && sys.cgi[i].sff.filename == filename {
			return sys.cgi[i].sff
		}
	}

	// Scan stage
	if sys.stage != nil && sys.stage.sff != nil && sys.stage.sff.filename == filename {
		return sys.stage.sff
	}

	// Scan common FX
	for _, ffx := range sys.ffx {
		if ffx != nil && ffx.sff != nil && ffx.sff.filename == filename {
			return ffx.sff
		}
	}

	return nil
}

// Deep loaders should be able to abort quickly when pre-match load is canceled.
func loadingCanceled() bool {
	return sys.loader.cancelRequested() || sys.gameEnd || sys.loader.state == LS_Cancel
}

// bufferedReadSeeker adds read-ahead buffering on top of a seekable source
// while keeping io.ReadSeeker semantics. Seek drops the buffer and
// repositions the source, so interleaved seek/read sequences stay correct.
// It turns the millions of tiny reads done by the SFF parsers into a few
// large sequential reads.
//
// The logical position is tracked explicitly: the source file sits ahead
// of it by up to one buffer of read-ahead data, so a relative seek must be
// resolved against the logical position, never forwarded to the source.
type bufferedReadSeeker struct {
	src io.ReadSeeker
	br  *bufio.Reader
	pos int64 // logical read position (what callers observe via Seek)
}

func newBufferedReadSeeker(src io.ReadSeeker, size int) *bufferedReadSeeker {
	if size <= 0 {
		size = 256 * 1024
	}
	b := &bufferedReadSeeker{src: src, br: bufio.NewReaderSize(src, size)}
	if p, err := src.Seek(0, io.SeekCurrent); err == nil {
		b.pos = p
	}
	return b
}

func (b *bufferedReadSeeker) Read(p []byte) (int, error) {
	n, err := b.br.Read(p)
	b.pos += int64(n)
	return n, err
}

func (b *bufferedReadSeeker) Seek(offset int64, whence int) (int64, error) {
	var target int64
	switch whence {
	case io.SeekStart:
		target = offset
	case io.SeekCurrent:
		target = b.pos + offset
	case io.SeekEnd:
		end, err := b.src.Seek(0, io.SeekEnd)
		if err != nil {
			return 0, err
		}
		target = end + offset
	default:
		return 0, fmt.Errorf("bufferedReadSeeker.Seek: invalid whence %d", whence)
	}
	n, err := b.src.Seek(target, io.SeekStart)
	if err != nil {
		return n, err
	}
	b.br.Reset(b.src)
	b.pos = target
	return n, nil
}

// Loads the full SFF file
func loadSff(filename string, char bool, isMainThread bool, isActPal bool) (*Sff, error) {
	if loadingCanceled() {
		return nil, ErrLoadingCanceled
	}
	// Borrow an existing SFF if possible
	if s := findActiveSff(filename); s != nil {
		return s, nil
	}

	s := newSff()
	s.filename = filename

	f, err := OpenFile(filename)
	if err != nil {
		return nil, err
	}

	defer func() {
		chk(f.Close())
	}()

	// All reads below go through the buffered seeker.
	bs := newBufferedReadSeeker(f, 256*1024)

	var lofs, tofs uint32
	if err := s.header.Read(bs, &lofs, &tofs); err != nil {
		return nil, err
	}

	// Load SFFv2 palettes
	if err := s.loadPalettes(bs, lofs); err != nil {
		return nil, err
	}

	// Load sprites
	spriteList := make([]*Sprite, int(s.header.NumberOfSprites))
	var prev *Sprite
	shofs := int64(s.header.FirstSpriteHeaderOffset)
	// Buffer the whole SFFv2 subheader table in one sequential read: a
	// seek plus ~10 tiny reads per sprite is pathologically slow on HDDs.
	var hdrBuf []byte
	if s.header.Version[0] != 1 && len(spriteList) > 0 {
		hdrBuf = make([]byte, len(spriteList)*28)
		if _, err := bs.Seek(shofs, 0); err != nil {
			return nil, err
		}
		if _, err := io.ReadFull(bs, hdrBuf); err != nil {
			return nil, err
		}
	}
	for i := 0; i < len(spriteList); i++ {
		if loadingCanceled() {
			return nil, ErrLoadingCanceled
		}
		spriteList[i] = newSprite()
		var xofs, size uint32
		var indexOfPrevious uint16
		switch s.header.Version[0] {
		case 1:
			bs.Seek(shofs, 0)
			if err := spriteList[i].readHeader(bs, &xofs, &size,
				&indexOfPrevious); err != nil {
				return nil, err
			}
		case 2:
			if err := spriteList[i].parseHeaderV2Bytes(hdrBuf[i*28:(i+1)*28],
				&xofs, &size, lofs, tofs, &indexOfPrevious); err != nil {
				return nil, err
			}
		}
		if size == 0 {
			if int(indexOfPrevious) < i {
				dst, src := spriteList[i], spriteList[int(indexOfPrevious)]
				if loadingCanceled() {
					return nil, ErrLoadingCanceled
				}
				// Moved to shareCopy() itself
				//sys.mainThreadTask <- func() {
				dst.shareCopy(src)
				//}
			} else {
				spriteList[i].palidx = 0 // index out of range
			}
		} else {
			switch s.header.Version[0] {
			case 1:
				isCharFirstSprite := char && (prev == nil || spriteList[i].Group == 0 && spriteList[i].Number == 0)
				if err := spriteList[i].read(bs, &s.header, shofs+32, size,
					xofs, prev, &s.palList, isCharFirstSprite); err != nil {
					return nil, err
				}
				if isActPal {
					if spriteList[i].Group == 0 && spriteList[i].Number == 0 {
						spriteList[i].Pal = nil
						spriteList[i].palidx = 0
					}
				}
			case 2:
				if err := spriteList[i].readV2(bs, int64(xofs), size); err != nil {
					return nil, err
				}
			}
			prev = spriteList[i]
		}
		if s.sprites[[2]uint16{spriteList[i].Group, spriteList[i].Number}] != nil {
			LogMessage("WARNING: Duplicate sprite key in %v: %v,%v (index %v ignored)", filename, spriteList[i].Group, spriteList[i].Number, i)
		} else {
			s.sprites[[2]uint16{spriteList[i].Group, spriteList[i].Number}] = spriteList[i]
		}
		if s.header.Version[0] == 1 {
			shofs = int64(xofs)
		} else {
			shofs += 28
		}
		if isMainThread {
			if loadingCanceled() {
				return nil, ErrLoadingCanceled
			}
			sys.runMainThreadTask()
		}
	}
	if loadingCanceled() {
		return nil, ErrLoadingCanceled
	}

	return s, nil
}

// Tracks SFFv1 palette sharing while reading sprite headers
type sffv1PalState struct {
	state           int
	current         int
	location        int64
	initialLocation int64
}

// Updates the current palette state based on the sprite header
func (p *sffv1PalState) update(sprite *Sprite, ps byte, xofs uint32) {
	if sprite.Group == 0 && sprite.Number == 0 {
		p.state = 2
		p.location = p.initialLocation
	} else if ps == 0 && p.state == 2 {
		p.state = 3
		p.current++
		p.location = int64(xofs - 768)
	} else if ps == 0 {
		if p.current == 0 {
			p.state = 1
		}
		p.current++
		p.location = int64(xofs - 768)
	}
}

// Reads an SFFv1 palette from the specified file offset
func readSffv1Palette(f io.ReadSeeker, read func(interface{}) error, offset int64) ([]uint32, error) {
	if offset <= 0 {
		return nil, nil
	}

	if _, err := f.Seek(offset, 0); err != nil {
		return nil, err
	}

	pal := make([]uint32, 256)
	var rgb [3]byte

	for i := range pal {
		if err := read(rgb[:]); err != nil {
			return nil, err
		}

		var alpha = byte(255)
		if i == 0 {
			alpha = 0
		}

		pal[i] = uint32(alpha)<<24 | uint32(rgb[2])<<16 | uint32(rgb[1])<<8 | uint32(rgb[0])
	}

	return pal, nil
}

// Loads a SFF with only specific sprites
func preloadSff(filename string, char bool, preloadSpr map[[2]uint16]bool) (*Sff, []int32, error) {
	sff := newSff()
	sff.filename = filename

	f, err := OpenFile(filename)
	if err != nil {
		return nil, nil, err
	}

	defer func() {
		chk(f.Close())
	}()

	// All reads below go through the buffered seeker.
	bs := newBufferedReadSeeker(f, 256*1024)
	isMainThread := currentGoroutineID() == sys.mainGoroutineID

	// Read SFF header
	var lofs, tofs uint32
	if err := sff.header.Read(bs, &lofs, &tofs); err != nil {
		return nil, nil, err
	}

	read := func(x interface{}) error {
		return binary.Read(bs, binary.LittleEndian, x)
	}

	// Build the SFFv2 palette index lazily: palette bytes are read on demand
	// instead of retaining every palette of every preloaded character SFF.
	if err := sff.initLazyPalettes(bs, lofs); err != nil {
		return nil, nil, err
	}

	// Prepare sprite reading
	var shofs, xofs, size uint32 = sff.header.FirstSpriteHeaderOffset, 0, 0
	var indexOfPrevious uint16
	var plShofs, plXofs, plSize uint32 = sff.header.FirstPaletteHeaderOffset, 0, 0
	var plIndexOfPrevious uint16
	pl := &PaletteList{}
	pl.init()
	spriteList := make([]*Sprite, int(sff.header.NumberOfSprites))
	var prev *Sprite
	preloadSprNum := len(preloadSpr)
	preloadRef := make(map[int]bool)
	headerXofs := make([]uint32, len(spriteList))
	headerSize := make([]uint32, len(spriteList))
	headerShofs32 := make([]int64, len(spriteList)) // only used with Version[0] == 1
	var palState sffv1PalState
	coloredPalette := -1
	// SFFv2 sprites often share palette headers, and multiple headers can
	// point at the same palette data; resolve and read each one only once.
	type palInfo struct{ ofs, size uint32 }
	palInfoCache := make(map[int]palInfo)
	palCache := make(map[palInfo][]uint32)
	// Buffer the SFFv2 subheader table in one sequential read (see loadSff).
	var hdrBuf []byte
	if sff.header.Version[0] != 1 && len(spriteList) > 0 {
		hdrBuf = make([]byte, len(spriteList)*28)
		if _, err := bs.Seek(int64(shofs), 0); err != nil {
			return nil, nil, err
		}
		if _, err := io.ReadFull(bs, hdrBuf); err != nil {
			return nil, nil, err
		}
	}
	// Find the SFFv2 palette marked as the character's colored palette
	if sff.header.Version[0] != 1 {
		for i := 0; i < int(sff.header.NumberOfPalettes); i++ {
			bs.Seek(int64(sff.header.FirstPaletteHeaderOffset)+int64(i*16), 0)
			var gn_ [3]int16
			if err := read(gn_[:]); err != nil {
				return nil, nil, err
			}
			if gn_[0] == 1 && gn_[1] == 1 {
				coloredPalette = i
			}
		}
	}

	for i := 0; i < len(spriteList); i++ {
		spriteList[i] = newSprite()
		spriteList[i].lazy = true
		spriteList[i].srcFile = filename
		spriteList[i].srcChar = char
		switch sff.header.Version[0] {
		case 1:
			bs.Seek(int64(shofs), 0)
			if err := spriteList[i].readHeader(bs, &xofs, &size, &indexOfPrevious); err != nil {
				return nil, nil, err
			}
			//Check if the sprite uses a shared palette or not, in this format every sprite needs to be checked.
			shofs = shofs + 32
			if i > 0 {
				var ps byte
				if err := read(&ps); err != nil {
					return nil, nil, err
				}
				palState.update(spriteList[i], ps, xofs)
			} else {
				palState.location = int64(xofs - 768)
				palState.initialLocation = palState.location
			}
			shofs = shofs - 32
			bs.Seek(-1, 1) //Return to where it was.
			headerShofs32[i] = int64(shofs + 32)
		case 2:
			if err := spriteList[i].parseHeaderV2Bytes(hdrBuf[i*28:(i+1)*28],
				&xofs, &size, lofs, tofs, &indexOfPrevious); err != nil {
				return nil, nil, err
			}
		}
		headerXofs[i] = xofs
		headerSize[i] = size
		if _, ok := preloadSpr[[...]uint16{spriteList[i].Group, spriteList[i].Number}]; ok || (prev == nil && spriteList[i].palidx < 0) {
			if ok {
				ok = sff.sprites[[...]uint16{spriteList[i].Group, spriteList[i].Number}] == nil
			}
			// sprite
			if size == 0 {
				base := int(indexOfPrevious)
				copyPal := func(srcIdx int) {
					dst, src := spriteList[i], spriteList[srcIdx]
					// Since loadSff() works incorrectly with this condition, maybe having it here wasn't ideal either
					// Preload caching tests also needed this copy to be instant
					//sys.mainThreadTask <- func() {
					dst.shareCopy(src)
					//}
					if spriteList[srcIdx].palidx < 0 || int(spriteList[srcIdx].palidx) >= len(pl.paletteMap) {
						spriteList[i].palidx = 0
					} else {
						spriteList[i].palidx = spriteList[srcIdx].palidx
					}
				}
				switch {
				case preloadRef[base]:
					copyPal(base)
				case base < i:
					bxofs, bsize := headerXofs[base], headerSize[base]
					if bsize > 0 {
						var err error
						switch sff.header.Version[0] {
						case 1:
							isCharFirstSprite := char && (prev == nil || spriteList[base].Group == 0 && spriteList[base].Number == 0)
							err = spriteList[base].read(bs, &sff.header, headerShofs32[base], bsize,
								bxofs, prev, pl, isCharFirstSprite)
						case 2:
							err = spriteList[base].readV2(bs, int64(bxofs), bsize)
						}
						if err != nil {
							return nil, nil, err
						}
						preloadRef[base] = true
						copyPal(base)
					} else {
						spriteList[i].palidx = 0
					}
				default:
					spriteList[i].palidx = 0 // index out of range
				}
			} else {
				switch sff.header.Version[0] {
				case 1:
					isCharFirstSprite := char && (prev == nil || spriteList[i].Group == 0 && spriteList[i].Number == 0)
					if err := spriteList[i].read(bs, &sff.header, int64(shofs+32), size,
						xofs, prev, pl, isCharFirstSprite); err != nil {
						return nil, nil, err
					}
				case 2:
					if err := spriteList[i].readV2(bs, int64(xofs), size); err != nil {
						return nil, nil, err
					}
				}
				if ok {
					// palette
					plXofs = xofs
					if sff.header.Version[0] == 1 {
						// Try palette from list
						spriteList[i].Pal = pl.Get(spriteList[i].palidx)
						if spriteList[i].palidx >= sys.cfg.Config.PaletteMax || spriteList[i].palidx < 0 {
							spriteList[i].palidx = 0
						}
						if spriteList[i].Pal == nil {
							spriteList[i].palidx = 0
						}
						// Base or shared sprites, force palette read from file (keeps shared ones in sync)
						if spriteList[i].Group == 0 && spriteList[i].Number == 0 || palState.state%2 == 0 {
							if pal, err := readSffv1Palette(bs, read, palState.location); err != nil {
								return nil, nil, err
							} else if pal != nil {
								spriteList[i].Pal = pal
								spriteList[i].palidx = 0 // shared
							}
							bs.Seek(int64(xofs), 0) // reset pointer to sprite data
						} else {
							// Unique palette, keep as is
							spriteList[i].palidx = 1
						}
						// Detect SFFv1 sprites that have their own entry but
						// physically use the same palette as the base palette.
						if spriteList[i].Pal != nil {
							basePal := pl.Get(0)
							if basePal != nil && len(spriteList[i].Pal) == len(basePal) {
								sameBase := true
								for j := range spriteList[i].Pal {
									if spriteList[i].Pal[j] != basePal[j] {
										sameBase = false
										break
									}
								}
								if sameBase {
									spriteList[i].sffv1BasePal = true
								}
							}
						}
					} else if spriteList[i].coldepth <= 8 {
						origPalidx := spriteList[i].palidx
						info, ok := palInfoCache[origPalidx]
						if !ok {
							plSize = 0
							plIndexOfPrevious = uint16(origPalidx)
							ip := plIndexOfPrevious + 1
							for plSize == 0 && ip != plIndexOfPrevious {
								ip = plIndexOfPrevious
								plShofs = sff.header.FirstPaletteHeaderOffset + uint32(ip)*16
								bs.Seek(int64(plShofs)+6, 0)
								if err := read(&plIndexOfPrevious); err != nil {
									return nil, nil, err
								}
								if err := read(&plXofs); err != nil {
									return nil, nil, err
								}
								if err := read(&plSize); err != nil {
									return nil, nil, err
								}
							}
							info = palInfo{ofs: plXofs, size: plSize}
							palInfoCache[origPalidx] = info
						}
						pal, ok := palCache[info]
						if !ok {
							var err error
							pal, err = sff.ReadPalette(bs, int64(lofs+info.ofs), info.size)
							if err != nil {
								return nil, nil, err
							}
							palCache[info] = pal
						}
						spriteList[i].Pal = pal

						//Uses palidx as if it were a boolean, used later to know if sprite's palette should be removed in favor of character's selected palette
						if origPalidx != coloredPalette {
							spriteList[i].palidx = 1
						} else {
							spriteList[i].palidx = 0
						}
					}
				}
				if prev == nil {
					prev = spriteList[i]
				}
			}
			preloadRef[i] = true
			if ok {
				sff.sprites[[...]uint16{spriteList[i].Group, spriteList[i].Number}] = spriteList[i]
				preloadSprNum--
				if preloadSprNum == 0 {
					break
				}
			}
		}
		if sff.header.Version[0] == 1 {
			shofs = xofs
		} else {
			shofs += 28
		}
		// shareCopy() queues texture copies on the main thread; drain them
		// here so the bounded mainThreadTask channel cannot fill up during
		// synchronous boot preloading.
		if isMainThread {
			sys.runMainThreadTask()
		}
	}

	// Build selectable palette list
	var preSelPal []int32
	var selPal []int32
	if sff.header.Version[0] != 1 && char {
		for i := 0; i < int(sff.header.NumberOfPalettes); i++ {
			bs.Seek(int64(sff.header.FirstPaletteHeaderOffset)+int64(i*16), 0)
			var gn_ [3]int16
			if err := read(gn_[:]); err != nil {
				return nil, nil, err
			}
			if gn_[0] == 1 && gn_[1] >= 1 && gn_[1] <= int16(sys.cfg.Config.PaletteMax) {
				preSelPal = append(preSelPal, int32(gn_[1]))
			}
			if len(preSelPal) >= sys.cfg.Config.PaletteMax {
				break
			}
		}
		for i := 0; i <= sys.cfg.Config.PaletteMax; i++ {
			for k := 0; k < len(preSelPal); k++ {
				if preSelPal[k] == int32(i) {
					selPal = append(selPal, int32(i))
				}
			}
			if len(preSelPal) == len(selPal) {
				break
			}
		}
	}
	// Keep the SFFv1 palettes loaded during preload available to animations using this SFF
	if sff.header.Version[0] == 1 {
		sff.palList = *pl
	}
	return sff, selPal, nil
}

// Loads all of a v2 SFF's palettes
// We also load all of them when preloading to avoid issues
// internPalette returns a shared copy of pal for identical palette contents.
// Bounded to avoid turning the interner into a new memory leak.
const maxInternedPalettes = 8192

var (
	internPalMu    sync.Mutex
	internPalRing  [maxInternedPalettes]palTexKey
	internPalCount int
	internPalNext  int
	internPalMap   = make(map[palTexKey][]uint32, maxInternedPalettes)
)

func internPalette(pal []uint32) []uint32 {
	if len(pal) == 0 {
		return pal
	}
	k := paletteHash(pal)
	internPalMu.Lock()
	defer internPalMu.Unlock()
	if old, ok := internPalMap[k]; ok {
		return old
	}
	shared := append([]uint32(nil), pal...)
	if internPalCount == maxInternedPalettes {
		delete(internPalMap, internPalRing[internPalNext])
	} else {
		internPalCount++
	}
	internPalRing[internPalNext] = k
	internPalNext = (internPalNext + 1) % maxInternedPalettes
	internPalMap[k] = shared
	return shared
}

// initLazyPalettes builds the SFFv2 palette index without reading any palette
// data. Palette bytes are read on demand by loadLazyPalette when Get() is
// called, so preloading a roster does not retain every palette of every SFF.
func (s *Sff) initLazyPalettes(f io.ReadSeeker, lofs uint32) error {
	if s.header.Version[0] == 1 {
		return nil
	}
	num := int(s.header.NumberOfPalettes)
	s.palLofs = lofs
	if num == 0 {
		return nil
	}
	le := binary.LittleEndian
	table := make([]byte, int64(num)*16)
	if _, err := f.Seek(int64(s.header.FirstPaletteHeaderOffset), io.SeekStart); err != nil {
		return err
	}
	if _, err := io.ReadFull(f, table); err != nil {
		return err
	}
	s.palHeaders = make([]sffPalEntry, num)
	s.palPhys = make([]int, num)
	uniquePals := make(map[[2]uint16]int, num)
	for i := 0; i < num; i++ {
		if loadingCanceled() {
			return ErrLoadingCanceled
		}
		eh := table[i*16 : (i+1)*16]
		gn := [3]uint16{le.Uint16(eh[0:2]), le.Uint16(eh[2:4]), le.Uint16(eh[4:6])}
		link := le.Uint16(eh[6:8])
		ofs := le.Uint32(eh[8:12])
		plSize := le.Uint32(eh[12:16])
		s.palHeaders[i] = sffPalEntry{ofs: ofs, size: plSize, link: link}
		s.palList.SetSource(i, nil)

		var idx int
		if old, ok := uniquePals[[2]uint16{gn[0], gn[1]}]; ok {
			idx = old
			s.palList.duplicatePals[idx] = append(s.palList.duplicatePals[idx], i)
			LogMessage("WARNING: Duplicate palette key in %v: %v,%v (%v/%v)", s.filename, gn[0], gn[1], i+1, num)
		} else if plSize == 0 {
			idx = int(link)
		} else {
			idx = i
		}
		uniquePals[[2]uint16{gn[0], gn[1]}] = idx
		s.palPhys[i] = idx
		s.palList.PalTable[[2]uint16{gn[0], gn[1]}] = idx
		s.palList.numcols[[2]uint16{gn[0], gn[1]}] = int(gn[2])
	}
	s.palList.load = func(idx int) []uint32 { return s.loadLazyPalette(idx) }
	return nil
}

// loadPalettePhysical reads one physical palette from the SFF file. Caller holds palMu.
func (s *Sff) loadPalettePhysical(phys int) []uint32 {
	if phys < 0 || phys >= len(s.palHeaders) {
		return nil
	}
	if s.palList.palettes[phys] != nil {
		return s.palList.palettes[phys]
	}
	// Follow link entries (and duplicate-key aliases) to the physical data.
	for depth := 0; depth < 8; depth++ {
		h := s.palHeaders[phys]
		if h.size > 0 {
			f, err := OpenFile(s.filename)
			if err != nil {
				return nil
			}
			pal, err := s.ReadPalette(f, int64(s.palLofs)+int64(h.ofs), h.size)
			f.Close()
			if err != nil || pal == nil {
				return nil
			}
			pal = internPalette(pal)
			s.palList.SetSource(phys, pal)
			return pal
		}
		next := int(h.link)
		if next < 0 || next >= len(s.palHeaders) || next == phys {
			return nil
		}
		phys = next
		if s.palList.palettes[phys] != nil {
			pal := s.palList.palettes[phys]
			s.palList.SetSource(next, pal)
			return pal
		}
	}
	return nil
}

func (s *Sff) loadLazyPalette(idx int) []uint32 {
	s.palMu.Lock()
	defer s.palMu.Unlock()
	if idx < 0 || idx >= len(s.palPhys) || len(s.palHeaders) == 0 {
		return nil
	}
	t0 := time.Now()
	defer func() {
		if slowLogEnabled {
			if d := time.Since(t0); d > 10*time.Millisecond {
				LogMessage("[slow] lazy palette %s idx=%d %dms", s.filename, idx, d.Milliseconds())
			}
		}
	}()
	phys := s.palPhys[idx]
	if phys != idx {
		if pal := s.loadPalettePhysical(phys); pal != nil {
			s.palList.SetSource(idx, pal)
		}
		return s.palList.palettes[s.palList.paletteMap[idx]]
	}
	return s.loadPalettePhysical(idx)
}

// https://github.com/ikemen-engine/Ikemen-GO/issues/3460
func (s *Sff) loadPalettes(f io.ReadSeeker, lofs uint32) error {
	if s.header.Version[0] == 1 {
		return nil
	}

	uniquePals := make(map[[2]uint16]int)

	// Read the whole palette header table in one sequential read: the
	// per-entry Seek + five tiny binary.Reads are pathologically slow on
	// HDDs for SFFs with thousands of palettes. Entry layout (16 bytes):
	// group u16, number u16, numcols u16, link u16, ofs u32, size u32.
	le := binary.LittleEndian
	var table []byte
	if s.header.NumberOfPalettes > 0 {
		table = make([]byte, int64(s.header.NumberOfPalettes)*16)
		if _, err := f.Seek(int64(s.header.FirstPaletteHeaderOffset), 0); err != nil {
			return err
		}
		if _, err := io.ReadFull(f, table); err != nil {
			return err
		}
	}

	for i := 0; i < int(s.header.NumberOfPalettes); i++ {
		if loadingCanceled() {
			return ErrLoadingCanceled
		}
		eh := table[i*16 : (i+1)*16]
		gn := [3]uint16{le.Uint16(eh[0:2]), le.Uint16(eh[2:4]), le.Uint16(eh[4:6])}
		link := le.Uint16(eh[6:8])
		ofs := le.Uint32(eh[8:12])
		plSize := le.Uint32(eh[12:16])
		var pal []uint32
		var idx int
		if old, ok := uniquePals[[2]uint16{gn[0], gn[1]}]; ok {
			// Duplicate key
			idx = old
			pal = s.palList.Get(old)
			LogMessage("WARNING: Duplicate palette key in %v: %v,%v (%v/%v)", s.filename, gn[0], gn[1], i+1, s.header.NumberOfPalettes)
		} else if plSize == 0 {
			// Linked palette
			idx = int(link)
			pal = s.palList.Get(idx)
		} else {
			// Unique palette
			var err error
			pal, err = s.ReadPalette(f, int64(lofs+ofs), plSize)
			if err != nil {
				return err
			}
			idx = i
		}
		uniquePals[[2]uint16{gn[0], gn[1]}] = idx
		s.palList.SetSource(i, pal)
		s.palList.PalTable[[2]uint16{gn[0], gn[1]}] = idx

		// Track SFFv2 palette entries that share the same physical palette.
		if idx != i {
			s.palList.duplicatePals[idx] = append(s.palList.duplicatePals[idx], i)
		}
		// Number of colors as specified in the SFF
		// We'll use a length check later instead because that's more reliable
		s.palList.numcols[[2]uint16{gn[0], gn[1]}] = int(gn[2])

		// This no longer seems necessary after merging select screen and ingame palette codes
		// Clear conflicting selectable palette mapping
		//if i <= sys.cfg.Config.PaletteMax &&
		//	s.palList.PalTable[[2]uint16{1, uint16(i+1)}] == s.palList.PalTable[[2]uint16{gn[0], gn[1]}] &&
		//	(gn[0] != 1 || gn[1] != uint16(i+1)) {
		//	s.palList.PalTable[[2]uint16{1, uint16(i+1)}] = -1
		//}
	}

	return nil
}

// Read one SFFv2 palette
func (s *Sff) ReadPalette(f io.ReadSeeker, offset int64, size uint32) ([]uint32, error) {
	if _, err := f.Seek(offset, io.SeekStart); err != nil {
		return nil, err
	}

	// Check how many colors are actually in the palette
	rawCount := int(size) / 4

	// Calculate necessary color depth in powers of 2 (optional)
	depth := 1
	for depth < rawCount {
		depth *= 2
	}

	// Clamp to hard limits
	if depth < 16 {
		depth = 16
	}
	if depth > 256 {
		depth = 256
	}

	// Allocate only what we need
	// Previously Ikemen always allocated 256 colors, but because of RemapPal we must respect the original color count
	pal := make([]uint32, depth)

	// Read the palette bytes in one go (bounded by the clamped depth)
	// instead of one binary.Read per color.
	n := rawCount
	if n > len(pal) {
		n = len(pal)
	}
	var raw [256 * 4]byte
	if n > 0 {
		if _, err := io.ReadFull(f, raw[:n*4]); err != nil {
			return nil, err
		}
	}

	// Loop through the entire allocated palette, not just the colors found in the file
	for i := 0; i < len(pal); i++ {
		var rgba [4]byte

		// Only use file data while within bounds; the rest defaults to 0
		if i < n {
			copy(rgba[:], raw[i*4:(i+1)*4])
		}

		// Fill in the alpha values
		if s.header.Version[2] == 0 { // Version 2.0.0.0 only? i.e. exclude 1.0.1.0 and 2.0.1.0?
			if i == 0 {
				rgba[3] = 0 // Index 0 forced transparent
			} else {
				rgba[3] = 255 // All others forced opaque
			}
		}

		pal[i] = uint32(rgba[3])<<24 | uint32(rgba[2])<<16 | uint32(rgba[1])<<8 | uint32(rgba[0])
	}

	return pal, nil
}

// Loads a char's selectable ACT palettes for the motif/scripts
// Used by things like palette selection and Turns faces colors
func (s *Sff) loadActPalettes(ref int) error {
	// No need to reopen the SFF since the preload already grabbed the palettes
	//f, err := OpenFile(filename)

	c := sys.sel.charlist[ref]
	maxPal := int(sys.cfg.Config.PaletteMax)

	// TODO: External .ACTs on SFFv2 without palette slots may cause color bleeding,
	// on sprites with unique palettes if a SFFv2 with Acts is loaded by sffNew, since is a simplified utility
	// and lacks the engine's palInfo/cgi logic to properly isolate palette remapping during rendering.
	searchDirs := []string{c.def, "", "data/"}

	// Read each palette
	for x := 0; x < len(c.pal_files) && x < len(c.pal); x++ {
		if c.pal_files[x] == "" {
			continue
		}

		palSlot := uint16(c.pal[x])
		targetIdx := int(palSlot) - 1

		if targetIdx < 0 || targetIdx >= maxPal {
			continue
		}

		palPath := SearchFile(c.pal_files[x], searchDirs)
		pal, err := readActPalette(palPath)
		if err != nil {
			LogMessage("Error reading " + palPath)
			continue
		}

		// Update the PalTable mapping
		s.palList.SetSource(targetIdx, pal)
		s.palList.PalTable[[2]uint16{1, palSlot}] = targetIdx
		s.palList.numcols[[2]uint16{1, palSlot}] = 256 // ACT files are always 256 colors
	}

	return nil
}

func (s *Sff) GetSprite(g, n uint16) *Sprite {
	if g == 0xFFFF {
		return nil
	}
	return s.sprites[[2]uint16{g, n}]
}

// Creates a copy of the sprite and its palette and returns a pointer to it
func (s *Sff) cloneSpriteWithPal(g, n uint16, pl *PaletteList) *Sprite {
	sys.runMainThreadTask() // Generate texture
	sp := s.GetSprite(g, n)
	if sp == nil {
		return nil
	}
	osp, pal := *sp, sp.GetPal(pl)
	osp.Pal = make([]uint32, len(pal))
	copy(osp.Pal, pal)
	return &osp
}

func captureScreen() {
	width, height := sys.window.GetSize()
	pixdata := make([]uint8, 4*width*height)
	img := image.NewNRGBA(image.Rect(0, 0, width, height))
	gfx.ReadPixels(pixdata, width, height)
	for i := 0; i < 4*width*height; i++ {
		j := i
		if gfx.GetName() != "Vulkan 1.3.239" {
			var x, y int
			x = i % (width * 4)
			y = i / (width * 4)
			j = x + (height-1-y)*width*4
		}
		if i%4 == 3 {
			pixdata[i] = 255 // Set the alpha value to 255
		}
		img.Pix[j] = pixdata[i]
	}

	// Sanitize WindowTitle for use in filenames
	re := regexp.MustCompile(`[<>:"/\\|?*]`)
	safeTitle := re.ReplaceAllString(sys.cfg.Config.WindowTitle, "_")
	safeTitle = strings.TrimSpace(safeTitle)
	safeTitle = strings.ReplaceAll(safeTitle, " ", "_")
	if safeTitle == "" {
		safeTitle = "ikemen"
	}

	for i := sys.captureNum; i < 999; i++ {
		filename := fmt.Sprintf("%s%s%03d.png", sys.cfg.Config.ScreenshotFolder, safeTitle, i)
		if _, err := os.Stat(filename); os.IsNotExist(err) {
			file, _ := os.Create(filename)
			defer file.Close()
			png.Encode(file, img)
			sys.captureNum = i
			break
		}
	}
}
