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
	"math"
	"os"
	"path/filepath"
	"strings"
	"time"
)

// videoRecorder is the active recorder, nil when not recording.
var videoRecorder *AVIRecorder

type aviIndexEntry struct {
	offset int64
	length int64
}

// AVIRecorder writes a single-stream MJPEG AVI (RIFF/AVI).
type AVIRecorder struct {
	f      *os.File
	width  int // encoded frame width
	height int // encoded frame height
	fps    int // nominal fps (frame rate cap)
	frames int

	riffSizePos int64
	avihPos     int64
	strhPos     int64
	moviListPos int64 // file offset of the 'LIST' fourcc of the movi list
	moviSizePos int64

	index        []aviIndexEntry
	maxFrameSize int
	moviEnd      int64

	// Asynchronous encode pipeline: capture (main thread) only hands
	// flipped RGBA frames to a worker goroutine, which optionally
	// downscales, JPEG-encodes and writes them. Encoding is far slower
	// than the frame rate on modest CPUs, so the AVI frame rate is
	// patched to the measured average: the file keeps its real duration
	// without duplicating frames (which would multiply its size).
	jobs    chan vidFrame
	done    chan struct{}
	pool    chan []byte // reusable RGBA buffers (capture side)
	scratch []byte      // row scratch for the vertical flip (capture side)

	capW, capH int       // window size at capture time
	start      time.Time // recording start

	err          error // first I/O error; further writes are skipped
	failedLogged bool
}

// vidFrame is one captured frame handed from the capture side (main
// thread) to the encode worker. pix is RGBA, top row first.
type vidFrame struct {
	pix []byte
}

func (a *AVIRecorder) pos() int64 {
	p, _ := a.f.Seek(0, io.SeekCurrent)
	return p
}

// setErr records the first write error so callers can report a truncated
// or incomplete recording instead of silently producing a broken file.
func (a *AVIRecorder) setErr(err error) {
	if err != nil && a.err == nil {
		a.err = err
	}
}

func (a *AVIRecorder) fourCC(s string) {
	if a.err != nil {
		return
	}
	_, err := a.f.Write([]byte(s))
	a.setErr(err)
}

func (a *AVIRecorder) u32(v uint32) {
	if a.err != nil {
		return
	}
	a.setErr(binary.Write(a.f, binary.LittleEndian, v))
}

func (a *AVIRecorder) u16(v uint16) {
	if a.err != nil {
		return
	}
	a.setErr(binary.Write(a.f, binary.LittleEndian, v))
}

func (a *AVIRecorder) patchU32(pos int64, v uint32) {
	if a.err != nil {
		return
	}
	cur := a.pos()
	var buf [4]byte
	binary.LittleEndian.PutUint32(buf[:], v)
	if _, err := a.f.Seek(pos, io.SeekStart); err != nil {
		a.setErr(err)
		return
	}
	if _, err := a.f.Write(buf[:]); err != nil {
		a.setErr(err)
		return
	}
	if _, err := a.f.Seek(cur, io.SeekStart); err != nil {
		a.setErr(err)
	}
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
	a := &AVIRecorder{f: f, width: width, height: height, fps: fps, start: time.Now()}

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
	if a.err != nil {
		_ = f.Close()
		return nil, fmt.Errorf("video header: %w", a.err)
	}
	return a, nil
}

// WriteFrame appends one JPEG frame. It returns the first write error and
// does not append further frames once the file is in a failed state.
func (a *AVIRecorder) WriteFrame(jpegData []byte) error {
	if a == nil || a.f == nil || len(jpegData) == 0 {
		return nil
	}
	if a.err != nil {
		return a.err
	}
	pos := a.pos()
	a.fourCC("00dc")
	a.u32(uint32(len(jpegData)))
	if a.err == nil {
		_, a.err = a.f.Write(jpegData)
	}
	if a.err == nil && len(jpegData)%2 == 1 {
		_, a.err = a.f.Write([]byte{0})
	}
	if a.err != nil {
		return a.err
	}
	a.index = append(a.index, aviIndexEntry{offset: pos - a.moviListPos, length: int64(len(jpegData))})
	if len(jpegData) > a.maxFrameSize {
		a.maxFrameSize = len(jpegData)
	}
	a.frames++
	// Keep the header valid after every frame: the game can terminate through
	// Lua's os.exit(), which bypasses shutdown() and any finalization.
	a.patchHeader(a.pos(), false)
	return a.err
}

// effectiveFPS is the measured average frame rate: frames written over the
// elapsed wall time. Clamped to the nominal fps.
func (a *AVIRecorder) effectiveFPS() float64 {
	elapsed := time.Since(a.start).Seconds()
	if a.frames <= 0 || elapsed < 0.05 {
		return float64(a.fps)
	}
	fps := float64(a.frames) / elapsed
	if fps > float64(a.fps) {
		fps = float64(a.fps)
	}
	if fps < 1 {
		fps = 1
	}
	return fps
}

// patchHeader refreshes the size/count fields. hasIndex is only true once the
// idx1 chunk has been appended by Close().
func (a *AVIRecorder) patchHeader(endPos int64, hasIndex bool) {
	moviEnd := endPos
	if hasIndex {
		// The movi list ends where idx1 begins; it was recorded on Close.
		moviEnd = a.moviEnd
	}
	fps := a.effectiveFPS()
	a.patchU32(a.moviSizePos, uint32(moviEnd-(a.moviSizePos+4)))
	a.patchU32(a.riffSizePos, uint32(endPos-8))
	flags := uint32(0)
	if hasIndex {
		flags = 0x10 // AVIF_HASINDEX
	}
	a.patchU32(a.avihPos+12, flags)
	a.patchU32(a.avihPos+0, uint32(1000000/fps))                 // dwMicroSecPerFrame
	a.patchU32(a.avihPos+4, uint32(float64(a.maxFrameSize)*fps)) // dwMaxBytesPerSec
	a.patchU32(a.avihPos+16, uint32(a.frames))                   // dwTotalFrames
	a.patchU32(a.avihPos+28, uint32(a.maxFrameSize))             // dwSuggestedBufferSize
	a.patchU32(a.strhPos+20, 1)                                  // dwScale
	a.patchU32(a.strhPos+24, uint32(math.Round(fps)))            // dwRate
	a.patchU32(a.strhPos+32, uint32(a.frames))                   // dwLength
	a.patchU32(a.strhPos+36, uint32(a.maxFrameSize))             // dwSuggestedBufferSize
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

	closeErr := a.f.Close()
	a.f = nil
	if a.err != nil {
		return fmt.Errorf("video write failed: %w", a.err)
	}
	return closeErr
}

// downscaleRGBA box-filters src (sw x sh) into dst (dw x dh).
func downscaleRGBA(dst, src []byte, dw, dh, sw, sh int) {
	for dy := 0; dy < dh; dy++ {
		sy0 := dy * sh / dh
		sy1 := (dy + 1) * sh / dh
		if sy1 <= sy0 {
			sy1 = sy0 + 1
		}
		for dx := 0; dx < dw; dx++ {
			sx0 := dx * sw / dw
			sx1 := (dx + 1) * sw / dw
			if sx1 <= sx0 {
				sx1 = sx0 + 1
			}
			var r, g, b, a uint32
			var n uint32
			for y := sy0; y < sy1; y++ {
				row := src[y*sw*4:]
				for x := sx0; x < sx1; x++ {
					p := row[x*4:]
					r += uint32(p[0])
					g += uint32(p[1])
					b += uint32(p[2])
					a += uint32(p[3])
					n++
				}
			}
			if n == 0 {
				n = 1
			}
			o := (dy*dw + dx) * 4
			dst[o] = byte(r / n)
			dst[o+1] = byte(g / n)
			dst[o+2] = byte(b / n)
			dst[o+3] = byte(a / n)
		}
	}
}

// captureVideoFrame reads the last presented frame back and hands it to
// the encode worker. It never blocks: when every pooled buffer is in
// flight the frame is simply dropped, so recording cannot stall the game.
func captureVideoFrame() {
	rec := videoRecorder
	if rec == nil || rec.f == nil || rec.jobs == nil {
		return
	}
	w, h := sys.window.GetSize()
	if w != rec.capW || h != rec.capH {
		return
	}
	var pix []byte
	select {
	case pix = <-rec.pool:
	default:
		return // worker is behind; drop this frame
	}
	gfx.ReadPixels(pix, w, h)
	// ReadPixels uses the GL convention (first row is the bottom): flip
	// rows in place into the top-down layout JPEG expects.
	stride := w * 4
	for y := 0; y < h/2; y++ {
		top := pix[y*stride : (y+1)*stride]
		bot := pix[(h-1-y)*stride : (h-y)*stride]
		copy(rec.scratch, top)
		copy(top, bot)
		copy(bot, rec.scratch)
	}
	select {
	case rec.jobs <- vidFrame{pix: pix}:
	default:
		rec.pool <- pix
	}
}

// encodeLoop runs on its own goroutine: it (optionally) downscales each
// captured frame, JPEG-encodes it and appends it to the AVI.
func (a *AVIRecorder) encodeLoop() {
	defer close(a.done)
	img := image.NewRGBA(image.Rect(0, 0, a.width, a.height))
	var buf bytes.Buffer
	buf.Grow(512 * 1024)
	scaled := a.width != a.capW || a.height != a.capH
	for job := range a.jobs {
		if scaled {
			downscaleRGBA(img.Pix, job.pix, a.width, a.height, a.capW, a.capH)
		} else {
			img.Pix = job.pix
		}
		buf.Reset()
		if err := jpeg.Encode(&buf, img, &jpeg.Options{Quality: 90}); err == nil && buf.Len() > 0 {
			if err := a.WriteFrame(buf.Bytes()); err != nil && !a.failedLogged {
				a.failedLogged = true
				LogMessage("Video recording failed: %v", err)
			}
		}
		select {
		case a.pool <- job.pix:
		default:
		}
	}
}

// videoRecordDir returns the folder for automatically named recordings:
// Config.ScreenshotFolder when set, otherwise save/.
func videoRecordDir() string {
	if d := strings.TrimSpace(sys.cfg.Config.ScreenshotFolder); d != "" {
		return d
	}
	return "save/"
}

// autoVideoRecordPath builds a timestamped output path so a new recording
// never overwrites a previous one.
func autoVideoRecordPath() string {
	dir := filepath.FromSlash(videoRecordDir())
	_ = os.MkdirAll(dir, 0o755)
	return filepath.Join(dir, "video_"+time.Now().Format("20060102_150405")+".avi")
}

// startVideoRecording begins recording presented frames to path.
func startVideoRecording(path string) bool {
	if videoRecorder != nil {
		return true
	}
	w, h := sys.window.GetSize()
	scale := float64(sys.cfg.Video.RecordScale)
	if scale < 0.1 {
		scale = 1
	}
	if scale > 1 {
		scale = 1
	}
	ew, eh := w, h
	if scale < 1 {
		// Keep dimensions even: some MJPEG decoders require it.
		ew = int(float64(w)*scale) &^ 1
		eh = int(float64(h)*scale) &^ 1
		if ew < 16 || eh < 16 {
			ew, eh = w, h
		}
	}
	rec, err := NewAVIRecorder(path, ew, eh, 60)
	if err != nil {
		LogMessage("Video recording disabled: %v", err)
		return false
	}
	rec.capW, rec.capH = w, h
	rec.jobs = make(chan vidFrame, 4)
	rec.done = make(chan struct{})
	rec.pool = make(chan []byte, 4)
	for i := 0; i < 4; i++ {
		rec.pool <- make([]byte, w*h*4)
	}
	rec.scratch = make([]byte, w*4)
	videoRecorder = rec
	go rec.encodeLoop()
	LogMessage("Recording video to %s (%dx%d @ 60 fps)", path, ew, eh)
	return true
}

// stopVideoRecording drains the encode worker, then finalizes the file.
func stopVideoRecording() {
	rec := videoRecorder
	if rec == nil {
		return
	}
	videoRecorder = nil
	if rec.jobs != nil {
		close(rec.jobs)
		<-rec.done
	}
	if err := rec.Close(); err != nil {
		LogMessage("Video recording close error: %v", err)
	}
	LogMessage("Video recording stopped")
}

// toggleVideoRecording is bound to F9: start/stop recording during play.
func toggleVideoRecording() {
	if videoRecorder != nil {
		stopVideoRecording()
		return
	}
	startVideoRecording(autoVideoRecordPath())
}
