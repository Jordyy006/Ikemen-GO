// Package d3d11abi holds tiny amd64 assembly stubs for D3D11 calls whose
// Windows x64 ABI cannot be expressed with syscall.SyscallN (float arguments
// passed in XMM registers). It is a separate package without cgo: Go refuses
// to build a cgo package that also contains Go assembly files.
package d3d11abi

// ClearDepthStencilView calls ID3D11DeviceContext::ClearDepthStencilView.
//
//	fn     - address of ClearDepthStencilView from the device context vtable
//	ctx    - ID3D11DeviceContext*
//	dsv    - ID3D11DepthStencilView*
//	flags  - D3D11_CLEAR_DEPTH (1)
//	depth  - float32 bits of the clear depth (e.g. 0x3F800000 = 1.0)
//	stencil- stencil value
//
//go:noescape
func ClearDepthStencilView(fn, ctx, dsv, flags, depthBits, stencil uintptr)
