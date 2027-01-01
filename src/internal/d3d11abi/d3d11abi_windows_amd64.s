#include "textflag.h"

// func ClearDepthStencilView(fn, ctx, dsv, flags, depthBits, stencil uintptr)
//
// Windows x64 ABI for ClearDepthStencilView(this, pDSV, Flags, Depth, Stencil):
//
//	RCX  = this (ctx)
//	RDX  = pDSV
//	R8   = ClearFlags
//	XMM3 = Depth (FLOAT)
//	[RSP+32] = StencilRef (5th argument on the stack, after 32-byte shadow space)
//
// The 48-byte frame keeps RSP 16-byte aligned before CALL and provides the
// 32-byte shadow space plus the stack slot for the 5th argument.
TEXT ·ClearDepthStencilView(SB), NOSPLIT, $48-48
	MOVQ	fn+0(FP), AX
	MOVQ	ctx+8(FP), CX
	MOVQ	dsv+16(FP), DX
	MOVQ	flags+24(FP), R8
	MOVSS	depthBits+32(FP), X3
	MOVQ	stencil+40(FP), R9
	MOVQ	R9, 32(SP)
	CALL	AX
	RET
