//go:build !(windows && amd64)

package d3d11abi

// ClearDepthStencilView is only implemented on windows/amd64.
func ClearDepthStencilView(fn, ctx, dsv, flags, depthBits, stencil uintptr) {}
