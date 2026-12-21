// Video export of a running match or replay: every presented frame is read
// back from the renderer and appended to an MJPEG AVI, which VLC plays and any
// video editor can cut. Enabled with -recordvideo <file.avi>.
package main

import (
	"bytes"
	"encoding/binary"
	"fmt"
	"image"
	"image/jpeg"
	"io"
	"os"
)

// videoRecorder is the active recorder, nil when -recordvideo is not used.
var videoRecorder *AVIRecorder

type aviIndexEntry struct {
	offset int64
	length int64
}

// AVIRecorder writes a single-stream MJPEG AVI (RIFF/AVI).
type AVIRecorder struct {
	f      *os.File
	width  int
	height int
	fps    int
	frames int

	riffSizePos int64
	avihPos     int64
	strhPos     int64
	moviListPos int64 // file offset of the 'LIST' fourcc of the movi list
	moviSizePos int64

	index        []aviIndexEntry
	maxFrameSize int
	moviEnd      int64
	pixBuf       []byte
}

func (a *AVIRecorder) pos() int64 {
	p, _ := a.f.Seek(0, io.SeekCurrent)
	return p
}

func (a *AVIRecorder) fourCC(s string) {
	_, _ = a.f.Write([]byte(s))
}

func (a *AVIRecorder) u32(v uint32) {
	_ = binary.Write(a.f, binary.LittleEndian, v)
}

func (a *AVIRecorder) u16(v uint16) {
	_ = binary.Write(a.f, binary.LittleEndian, v)
}

func (a *AVIRecorder) patchU32(pos int64, v uint32) {
	cur := a.pos()
	var buf [4]byte
	binary.LittleEndian.PutUint32(buf[:], v)
	_, _ = a.f.Seek(pos, io.SeekStart)
	_, _ = a.f.Write(buf[:])
	_, _ = a.f.Seek(cur, io.SeekStart)
}

// NewAVIRecorder creates path and writes the AVI header placeholders.
func NewAVIRecorder(path string, width, height, fps int) (*AVIRecorder, error) {
	if width <= 0 || height <= 0 || fps <= 0 {
		return nil, fmt.Errorf("invalid video size %dx%d@%d", width, height, fps)
	}
	f, err := os.Create(path)
	if err != nil {
		return nil, err
	}
	a := &AVIRecorder{f: f, width: width, height: height, fps: fps,
		pixBuf: make([]byte, width*height*4)}

	a.fourCC("RIFF")
	a.riffSizePos = a.pos()
	a.u32(0) // patched on Close
	a.fourCC("AVI ")

	// hdrl: avih (64 bytes incl. header) + strl (120 bytes incl. header).
	a.fourCC("LIST")
	a.u32(184)
	a.fourCC("hdrl")

	a.fourCC("avih")
	a.u32(56)
	a.avihPos = a.pos()
	a.u32(uint32(1000000 / fps)) // dwMicroSecPerFrame
	a.u32(0)                     // dwMaxBytesPerSec (patched)
	a.u32(0)                     // dwPaddingGranularity
	a.u32(0x10)                  // dwFlags: AVIF_HASINDEX
	a.u32(0)                     // dwTotalFrames (patched)
	a.u32(0)                     // dwInitialFrames
	a.u32(1)                     // dwStreams
	a.u32(0)                     // dwSuggestedBufferSize (patched)
	a.u32(uint32(width))
	a.u32(uint32(height))
	for i := 0; i < 4; i++ {
		a.u32(0) // dwReserved
	}

	a.fourCC("LIST")
	a.u32(112)
	a.fourCC("strl")

	a.fourCC("strh")
	a.u32(56)
	a.strhPos = a.pos()
	a.fourCC("vids")
	a.fourCC("MJPG")
	a.u32(0) // dwFlags
	a.u16(0) // wPriority
	a.u16(0) // wLanguage
	a.u32(0) // dwInitialFrames
	a.u32(1) // dwScale
	a.u32(uint32(fps))
	a.u32(0)          // dwStart
	a.u32(0)          // dwLength (patched)
	a.u32(0)          // dwSuggestedBufferSize (patched)
	a.u32(0xFFFFFFFF) // dwQuality
	a.u32(0)          // dwSampleSize
	a.u16(0)          // rcFrame.left
	a.u16(0)          // rcFrame.top
	a.u16(uint16(width))
	a.u16(uint16(height))

	a.fourCC("strf")
	a.u32(40)
	a.u32(40) // biSize
	a.u32(uint32(width))
	a.u32(uint32(height))
	a.u16(1)  // biPlanes
	a.u16(24) // biBitCount
	a.fourCC("MJPG")
	a.u32(uint32(width * height * 3)) // biSizeImage
	a.u32(0)                          // biXPelsPerMeter
	a.u32(0)                          // biYPelsPerMeter
	a.u32(0)                          // biClrUsed
	a.u32(0)                          // biClrImportant

	a.moviListPos = a.pos()
	a.fourCC("LIST")
	a.moviSizePos = a.pos()
	a.u32(0) // patched on Close
	a.fourCC("movi")
	return a, nil
}

// WriteFrame appends one JPEG frame.
func (a *AVIRecorder) WriteFrame(jpegData []byte) {
	if a == nil || a.f == nil || len(jpegData) == 0 {
		return
	}
	pos := a.pos()
	a.fourCC("00dc")
	a.u32(uint32(len(jpegData)))
	_, _ = a.f.Write(jpegData)
	if len(jpegData)%2 == 1 {
		_, _ = a.f.Write([]byte{0})
	}
	a.index = append(a.index, aviIndexEntry{offset: pos - a.moviListPos, length: int64(len(jpegData))})
	if len(jpegData) > a.maxFrameSize {
		a.maxFrameSize = len(jpegData)
	}
	a.frames++
	// Keep the header valid after every frame: the game can terminate through
	// Lua's os.exit(), which bypasses shutdown() and any finalization.
	a.patchHeader(a.pos(), false)
}

// patchHeader refreshes the size/count fields. hasIndex is only true once the
// idx1 chunk has been appended by Close().
func (a *AVIRecorder) patchHeader(endPos int64, hasIndex bool) {
	moviEnd := endPos
	if hasIndex {
		// The movi list ends where idx1 begins; it was recorded on Close.
		moviEnd = a.moviEnd
	}
	a.patchU32(a.moviSizePos, uint32(moviEnd-(a.moviSizePos+4)))
	a.patchU32(a.riffSizePos, uint32(endPos-8))
	flags := uint32(0)
	if hasIndex {
		flags = 0x10 // AVIF_HASINDEX
	}
	a.patchU32(a.avihPos+12, flags)
	a.patchU32(a.avihPos+4, uint32(a.maxFrameSize*a.fps)) // dwMaxBytesPerSec
	a.patchU32(a.avihPos+16, uint32(a.frames))            // dwTotalFrames
	a.patchU32(a.avihPos+28, uint32(a.maxFrameSize))      // dwSuggestedBufferSize
	a.patchU32(a.strhPos+32, uint32(a.frames))            // dwLength
	a.patchU32(a.strhPos+36, uint32(a.maxFrameSize))      // dwSuggestedBufferSize
}

// Close appends the index and finalizes the header.
func (a *AVIRecorder) Close() error {
	if a == nil || a.f == nil {
		return nil
	}
	a.moviEnd = a.pos()

	a.fourCC("idx1")
	a.u32(uint32(16 * len(a.index)))
	for _, e := range a.index {
		a.fourCC("00dc")
		a.u32(0x10) // AVIIF_KEYFRAME
		a.u32(uint32(e.offset))
		a.u32(uint32(e.length))
	}
	a.patchHeader(a.pos(), true)

	err := a.f.Close()
	a.f = nil
	return err
}

// captureVideoFrame reads the last presented frame back and appends it.
func captureVideoFrame() {
	if videoRecorder == nil || videoRecorder.f == nil {
		return
	}
	w, h := sys.window.GetSize()
	if w != videoRecorder.width || h != videoRecorder.height {
		return
	}
	pix := videoRecorder.pixBuf
	gfx.ReadPixels(pix, w, h)
	img := image.NewRGBA(image.Rect(0, 0, w, h))
	// ReadPixels uses the GL convention (first row is the bottom): flip.
	for y := 0; y < h; y++ {
		copy(img.Pix[y*img.Stride:(y+1)*img.Stride], pix[(h-1-y)*w*4:(h-y)*w*4])
	}
	var buf bytes.Buffer
	if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 90}); err != nil {
		return
	}
	videoRecorder.WriteFrame(buf.Bytes())
}
