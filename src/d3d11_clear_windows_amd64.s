#include "textflag.h"

// func d3dClearDepthStencilView(fn, ctx, dsv, flags, depthBits, stencil uintptr)
//
// Calls ID3D11DeviceContext::ClearDepthStencilView through the Windows x64
// ABI: the FLOAT Depth parameter cannot be passed with syscall.SyscallN
// (which only loads integer registers), so it is loaded into XMM3 here.
TEXT ·d3dClearDepthStencilView(SB), NOSPLIT, $0-48
	MOVQ fn+0(FP), AX
	MOVQ ctx+8(FP), CX
	MOVQ dsv+16(FP), DX
	MOVQ flags+24(FP), R8
	MOVSS depthBits+32(FP), X3
	MOVQ stencil+40(FP), R9
	CALL AX
	RET
