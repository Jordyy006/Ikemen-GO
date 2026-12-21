//go:build !windows

package main

// newD3D11Renderers is the non-Windows fallback: Direct3D 11 is unavailable,
// so fall back to the OpenGL 3.3 backend.
func newD3D11Renderers() (Renderer, FontRenderer) {
	println("Direct3D 11: not available on this platform, falling back to OpenGL 3.3")
	return &Renderer_GL33{}, &FontRenderer_GL33{}
}
