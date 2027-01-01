// Direct3D 11 COM binding (Windows only), implemented in pure Go through
// vtable calls (syscall.SyscallN) - no cgo required.
//
// The vtable layouts follow the public Direct3D 11 / DXGI headers
// (d3d11.h / dxgi.h), which are a stable ABI.
package main

import (
	"fmt"
	"syscall"
	"unsafe"

	"golang.org/x/sys/windows"
)

// ---------------------------------------------------------------------------
// Loading
// ---------------------------------------------------------------------------

var (
	d3d11DLL               windows.Handle
	dxgiDLL                windows.Handle
	d3dcompDLL             windows.Handle
	procD3D11CreateDevice  uintptr
	procCreateDXGIFactory1 uintptr
	procD3DCompile         uintptr
)

func d3d11LoadLibraries() error {
	if d3d11DLL != 0 {
		return nil
	}
	var err error
	if d3d11DLL, err = windows.LoadLibrary("d3d11.dll"); err != nil {
		return fmt.Errorf("d3d11: load d3d11.dll: %w", err)
	}
	if dxgiDLL, err = windows.LoadLibrary("dxgi.dll"); err != nil {
		return fmt.Errorf("d3d11: load dxgi.dll: %w", err)
	}
	// d3dcompiler_47 ships with Windows 10+; fall back to _46/_43 names.
	for _, name := range []string{"d3dcompiler_47.dll", "d3dcompiler_46.dll", "d3dcompiler_43.dll"} {
		if d3dcompDLL, err = windows.LoadLibrary(name); err == nil {
			break
		}
	}
	if d3dcompDLL == 0 {
		return fmt.Errorf("d3d11: no d3dcompiler DLL found")
	}
	if procD3D11CreateDevice, err = windows.GetProcAddress(d3d11DLL, "D3D11CreateDevice"); err != nil {
		return fmt.Errorf("d3d11: D3D11CreateDevice: %w", err)
	}
	if procCreateDXGIFactory1, err = windows.GetProcAddress(dxgiDLL, "CreateDXGIFactory1"); err != nil {
		return fmt.Errorf("d3d11: CreateDXGIFactory1: %w", err)
	}
	if procD3DCompile, err = windows.GetProcAddress(d3dcompDLL, "D3DCompile"); err != nil {
		return fmt.Errorf("d3d11: D3DCompile: %w", err)
	}
	return nil
}

// ---------------------------------------------------------------------------
// GUIDs
// ---------------------------------------------------------------------------

var (
	iidIDXGIFactory    = [16]byte{0xec, 0x66, 0x71, 0x7b, 0xc7, 0x21, 0xae, 0x44, 0xb2, 0x1a, 0xc9, 0xae, 0x32, 0x1a, 0xe3, 0x69}
	iidID3D11Texture2D = [16]byte{0xf2, 0xaa, 0x15, 0x6f, 0x08, 0xd2, 0x89, 0x4e, 0x9a, 0xb4, 0x48, 0x95, 0x35, 0xd3, 0x4f, 0x9c}
	iidID3D11Buffer    = [16]byte{0xaa, 0xeb, 0x1e, 0x48, 0x0d, 0x22, 0xe2, 0x4f, 0xb9, 0x5f, 0x6e, 0x8f, 0x32, 0x3a, 0x9a, 0x6c}
)

// ---------------------------------------------------------------------------
// Vtable structs (slot order per d3d11.h / dxgi.h)
// ---------------------------------------------------------------------------

type d3dIUnknownVtbl struct {
	QueryInterface uintptr
	AddRef         uintptr
	Release        uintptr
}

type d3dObject struct {
	Vtbl *d3dIUnknownVtbl
}

func (o *d3dObject) release() {
	if o == nil || o.Vtbl == nil {
		return
	}
	syscall.SyscallN(o.Vtbl.Release, uintptr(unsafe.Pointer(o)))
}

type d3dDeviceVtbl struct {
	d3dIUnknownVtbl
	CreateBuffer                         uintptr
	CreateTexture1D                      uintptr
	CreateTexture2D                      uintptr
	CreateTexture3D                      uintptr
	CreateShaderResourceView             uintptr
	CreateUnorderedAccessView            uintptr
	CreateRenderTargetView               uintptr
	CreateDepthStencilView               uintptr
	CreateInputLayout                    uintptr
	CreateVertexShader                   uintptr
	CreateGeometryShader                 uintptr
	CreateGeometryShaderWithStreamOutput uintptr
	CreatePixelShader                    uintptr
	CreateHullShader                     uintptr
	CreateDomainShader                   uintptr
	CreateComputeShader                  uintptr
	CreateClassLinkage                   uintptr
	CreateBlendState                     uintptr
	CreateDepthStencilState              uintptr
	CreateRasterizerState                uintptr
	CreateSamplerState                   uintptr
	CreateQuery                          uintptr
	CreatePredicate                      uintptr
	CreateCounter                        uintptr
	CreateDeferredContext                uintptr
	OpenSharedResource                   uintptr
	CheckFormatSupport                   uintptr
	CheckMultisampleQualityLevels        uintptr
	CheckCounterInfo                     uintptr
	CheckCounter                         uintptr
	CheckFeatureSupport                  uintptr
	GetPrivateData                       uintptr
	SetPrivateData                       uintptr
	SetPrivateDataInterface              uintptr
	GetFeatureLevel                      uintptr
	GetCreationFlags                     uintptr
	GetDeviceRemovedReason               uintptr
	GetImmediateContext                  uintptr
	SetExceptionMode                     uintptr
	GetExceptionMode                     uintptr
}

type d3dDevice struct {
	Vtbl *d3dDeviceVtbl
}

func (d *d3dDevice) release() {
	if d != nil {
		(*d3dObject)(unsafe.Pointer(d)).release()
	}
}

type d3dContextVtbl struct {
	d3dIUnknownVtbl
	GetDevice                                 uintptr
	GetPrivateData                            uintptr
	SetPrivateData                            uintptr
	SetPrivateDataInterface                   uintptr
	VSSetConstantBuffers                      uintptr
	PSSetShaderResources                      uintptr
	PSSetShader                               uintptr
	PSSetSamplers                             uintptr
	VSSetShader                               uintptr
	DrawIndexed                               uintptr
	Draw                                      uintptr
	Map                                       uintptr
	Unmap                                     uintptr
	PSSetConstantBuffers                      uintptr
	IASetInputLayout                          uintptr
	IASetVertexBuffers                        uintptr
	IASetIndexBuffer                          uintptr
	DrawIndexedInstanced                      uintptr
	DrawInstanced                             uintptr
	GSSetConstantBuffers                      uintptr
	GSSetShader                               uintptr
	IASetPrimitiveTopology                    uintptr
	VSSetShaderResources                      uintptr
	VSSetSamplers                             uintptr
	Begin                                     uintptr
	End                                       uintptr
	GetData                                   uintptr
	SetPredication                            uintptr
	GSSetShaderResources                      uintptr
	GSSetSamplers                             uintptr
	OMSetRenderTargets                        uintptr
	OMSetRenderTargetsAndUnorderedAccessViews uintptr
	OMSetBlendState                           uintptr
	OMSetDepthStencilState                    uintptr
	SOSetTargets                              uintptr
	DrawAuto                                  uintptr
	DrawIndexedInstancedIndirect              uintptr
	DrawInstancedIndirect                     uintptr
	Dispatch                                  uintptr
	DispatchIndirect                          uintptr
	RSSetState                                uintptr
	RSSetViewports                            uintptr
	RSSetScissorRects                         uintptr
	CopySubresourceRegion                     uintptr
	CopyResource                              uintptr
	UpdateSubresource                         uintptr
	CopyStructureCount                        uintptr
	ClearRenderTargetView                     uintptr
	ClearUnorderedAccessViewUint              uintptr
	ClearUnorderedAccessViewFloat             uintptr
	ClearDepthStencilView                     uintptr
	GenerateMips                              uintptr
	SetResourceMinLOD                         uintptr
	GetResourceMinLOD                         uintptr
	ResolveSubresource                        uintptr
	ExecuteCommandList                        uintptr
	HSSetShaderResources                      uintptr
	HSSetShader                               uintptr
	HSSetSamplers                             uintptr
	HSSetConstantBuffers                      uintptr
	DSSetShaderResources                      uintptr
	DSSetShader                               uintptr
	DSSetSamplers                             uintptr
	DSSetConstantBuffers                      uintptr
	CSSetShaderResources                      uintptr
	CSSetUnorderedAccessViews                 uintptr
	CSSetShader                               uintptr
	CSSetSamplers                             uintptr
	CSSetConstantBuffers                      uintptr
	VSGetConstantBuffers                      uintptr
	PSGetShaderResources                      uintptr
	PSGetShader                               uintptr
	PSGetSamplers                             uintptr
	VSGetShader                               uintptr
	PSGetConstantBuffers                      uintptr
	IAGetInputLayout                          uintptr
	IAGetVertexBuffers                        uintptr
	IAGetIndexBuffer                          uintptr
	GSGetConstantBuffers                      uintptr
	GSGetShader                               uintptr
	IAGetPrimitiveTopology                    uintptr
	VSGetShaderResources                      uintptr
	VSGetSamplers                             uintptr
	GetPredication                            uintptr
	GSGetShaderResources                      uintptr
	GSGetSamplers                             uintptr
	OMGetRenderTargets                        uintptr
	OMGetRenderTargetsAndUnorderedAccessViews uintptr
	OMGetBlendState                           uintptr
	OMGetDepthStencilState                    uintptr
	SOGetTargets                              uintptr
	RSGetState                                uintptr
	RSGetViewports                            uintptr
	RSGetScissorRects                         uintptr
	HSGetShaderResources                      uintptr
	HSGetShader                               uintptr
	HSGetSamplers                             uintptr
	HSGetConstantBuffers                      uintptr
	DSGetShaderResources                      uintptr
	DSGetShader                               uintptr
	DSGetSamplers                             uintptr
	DSGetConstantBuffers                      uintptr
	CSGetShaderResources                      uintptr
	CSGetUnorderedAccessViews                 uintptr
	CSGetShader                               uintptr
	CSGetSamplers                             uintptr
	CSGetConstantBuffers                      uintptr
	ClearState                                uintptr
	Flush                                     uintptr
	GetType                                   uintptr
	GetContextFlags                           uintptr
	FinishCommandList                         uintptr
}

type d3dContext struct {
	Vtbl *d3dContextVtbl
}

func (c *d3dContext) release() {
	if c != nil {
		(*d3dObject)(unsafe.Pointer(c)).release()
	}
}

type dxgiSwapChainVtbl struct {
	d3dIUnknownVtbl
	SetPrivateData          uintptr
	SetPrivateDataInterface uintptr
	GetPrivateData          uintptr
	GetParent               uintptr
	GetDevice               uintptr
	Present                 uintptr
	GetBuffer               uintptr
	SetFullscreenState      uintptr
	GetFullscreenState      uintptr
	GetDesc                 uintptr
	ResizeBuffers           uintptr
	ResizeTarget            uintptr
	GetContainingOutput     uintptr
	GetFrameStatistics      uintptr
	GetLastPresentCount     uintptr
}

type dxgiSwapChain struct {
	Vtbl *dxgiSwapChainVtbl
}

func (s *dxgiSwapChain) release() {
	if s != nil {
		(*d3dObject)(unsafe.Pointer(s)).release()
	}
}

type dxgiFactoryVtbl struct {
	d3dIUnknownVtbl
	SetPrivateData          uintptr
	SetPrivateDataInterface uintptr
	GetPrivateData          uintptr
	GetParent               uintptr
	EnumAdapters            uintptr
	MakeWindowAssociation   uintptr
	GetWindowAssociation    uintptr
	CreateSwapChain         uintptr
	CreateSoftwareAdapter   uintptr
}

type dxgiFactory struct {
	Vtbl *dxgiFactoryVtbl
}

func (f *dxgiFactory) release() {
	if f != nil {
		(*d3dObject)(unsafe.Pointer(f)).release()
	}
}

type d3dBlobVtbl struct {
	d3dIUnknownVtbl
	GetBufferPointer uintptr
	GetBufferSize    uintptr
}

type d3dBlob struct {
	Vtbl *d3dBlobVtbl
}

func (b *d3dBlob) release() {
	if b != nil {
		(*d3dObject)(unsafe.Pointer(b)).release()
	}
}

func (b *d3dBlob) bytes() []byte {
	if b == nil {
		return nil
	}
	ptr, _, _ := syscall.SyscallN(b.Vtbl.GetBufferPointer, uintptr(unsafe.Pointer(b)))
	size, _, _ := syscall.SyscallN(b.Vtbl.GetBufferSize, uintptr(unsafe.Pointer(b)))
	if ptr == 0 || size == 0 {
		return nil
	}
	out := make([]byte, size)
	copy(out, unsafe.Slice((*byte)(unsafe.Pointer(ptr)), size))
	return out
}

// ---------------------------------------------------------------------------
// Descriptor structs (layouts per d3d11.h / dxgi.h)
// ---------------------------------------------------------------------------

type dxgiRational struct {
	Numerator   uint32
	Denominator uint32
}

type dxgiSampleDesc struct {
	Count   uint32
	Quality uint32
}

type dxgiModeDesc struct {
	Width            uint32
	Height           uint32
	RefreshRate      dxgiRational
	Format           uint32
	ScanlineOrdering uint32
	Scaling          uint32
}

type dxgiSwapChainDesc struct {
	BufferDesc   dxgiModeDesc
	SampleDesc   dxgiSampleDesc
	BufferUsage  uint32
	BufferCount  uint32
	OutputWindow uintptr
	Windowed     uint32
	SwapEffect   uint32
	Flags        uint32
}

type d3dTexture2DDesc struct {
	Width          uint32
	Height         uint32
	MipLevels      uint32
	ArraySize      uint32
	Format         uint32
	SampleDesc     dxgiSampleDesc
	Usage          uint32
	BindFlags      uint32
	CPUAccessFlags uint32
	MiscFlags      uint32
}

type d3dBufferDesc struct {
	ByteWidth       uint32
	Usage           uint32
	BindFlags       uint32
	CPUAccessFlags  uint32
	MiscFlags       uint32
	StructureStride uint32
}

type d3dSubresourceData struct {
	PSysMem          uintptr
	SysMemPitch      uint32
	SysMemSlicePitch uint32
}

type d3dQueryDesc struct {
	Query     uint32
	MiscFlags uint32
}

type d3dMappedSubresource struct {
	PData      uintptr
	RowPitch   uint32
	DepthPitch uint32
}

type d3dViewport struct {
	TopLeftX float32
	TopLeftY float32
	Width    float32
	Height   float32
	MinDepth float32
	MaxDepth float32
}

type d3dBox struct {
	Left, Top, Front, Right, Bottom, Back uint32
}

type d3dInputElementDesc struct {
	SemanticName         *byte
	SemanticIndex        uint32
	Format               uint32
	InputSlot            uint32
	AlignedByteOffset    uint32
	InputSlotClass       uint32
	InstanceDataStepRate uint32
}

type d3dSamplerDesc struct {
	Filter         uint32
	AddressU       uint32
	AddressV       uint32
	AddressW       uint32
	MipLODBias     float32
	MaxAnisotropy  uint32
	ComparisonFunc uint32
	BorderColor    [4]float32
	MinLOD         float32
	MaxLOD         float32
}

type d3dRenderTargetBlendDesc struct {
	BlendEnable           uint32
	SrcBlend              uint32
	DestBlend             uint32
	BlendOp               uint32
	SrcBlendAlpha         uint32
	DestBlendAlpha        uint32
	BlendOpAlpha          uint32
	RenderTargetWriteMask uint8
}

type d3dBlendDesc struct {
	AlphaToCoverageEnable  uint32
	IndependentBlendEnable uint32
	RenderTarget           [8]d3dRenderTargetBlendDesc
}

type d3dRasterizerDesc struct {
	FillMode              uint32
	CullMode              uint32
	FrontCounterClockwise uint32
	DepthBias             int32
	DepthBiasClamp        float32
	SlopeScaledDepthBias  float32
	DepthClipEnable       uint32
	ScissorEnable         uint32
	MultisampleEnable     uint32
	AntialiasedLineEnable uint32
}

type d3dSRVDesc struct {
	Format        uint32
	ViewDimension uint32
	Texture2D     struct {
		MostDetailedMip uint32
		MipLevels       uint32
	}
}

type d3dDepthStencilOpDesc struct {
	StencilFailOp      uint32
	StencilDepthFailOp uint32
	StencilPassOp      uint32
	StencilFunc        uint32
}

type d3dDepthStencilDesc struct {
	DepthEnable      uint32
	DepthWriteMask   uint32
	DepthFunc        uint32
	StencilEnable    uint32
	StencilReadMask  uint8
	StencilWriteMask uint8
	FrontFace        d3dDepthStencilOpDesc
	BackFace         d3dDepthStencilOpDesc
}

// ---------------------------------------------------------------------------
// Constants
// ---------------------------------------------------------------------------

const (
	dxgiFormatUnknown           = 0
	dxgiFormatR8UNORM           = 61
	dxgiFormatR8G8B8A8UNORM     = 28
	dxgiFormatB8G8R8A8UNORM     = 87
	dxgiFormatR32Float          = 41
	dxgiFormatR16G16B16A16Float = 10
	dxgiFormatR32G32B32A32Float = 2
	dxgiFormatD32Float          = 40
)

const (
	d3dUsageDefault = 0
	d3dUsageDynamic = 2
	d3dUsageStaging = 3
)

const (
	d3dBindVertexBuffer   = 0x1
	d3dBindIndexBuffer    = 0x2
	d3dBindConstantBuffer = 0x4
	d3dBindShaderResource = 0x8
	d3dBindRenderTarget   = 0x20
	d3dBindDepthStencil   = 0x40
)

const (
	d3dCPUAccessWrite = 0x10000 // D3D11_CPU_ACCESS_WRITE
	d3dCPUAccessRead  = 0x20000 // D3D11_CPU_ACCESS_READ
)

const (
	d3d11ResourceMiscGenerateMips = 0x1
)

const (
	d3dMapWriteDiscard = 4
	d3dMapRead         = 1
)

const (
	d3dDriverTypeHardware = 1
	d3dDriverTypeWARP     = 5
)

const (
	d3dBlendZero        = 1
	d3dBlendOne         = 2
	d3dBlendSrcColor    = 3
	d3dBlendInvSrcColor = 4
	d3dBlendSrcAlpha    = 5
	d3dBlendInvSrcAlpha = 6
	d3dBlendDstAlpha    = 7
	d3dBlendInvDstAlpha = 8
	d3dBlendDstColor    = 9
	d3dBlendInvDstColor = 10
	d3dBlendSrcAlphaSat = 11
)

const (
	d3dBlendOpAdd         = 1
	d3dBlendOpSubtract    = 2
	d3dBlendOpRevSubtract = 3
	d3dBlendOpMin         = 4
	d3dBlendOpMax         = 5
)

const (
	d3dPrimitiveTopologyPointList     = 1
	d3dPrimitiveTopologyLineStrip     = 3
	d3dPrimitiveTopologyTriangleStrip = 5
	d3dPrimitiveTopologyTriangleList  = 4
)

// ---------------------------------------------------------------------------
// Creation helpers
// ---------------------------------------------------------------------------

func d3d11CreateDevice() (dev *d3dDevice, ctx *d3dContext, featureLevel uint32, err error) {
	levels := [3]uint32{0xB000, 0xA100, 0xA000} // 11_0, 10_1, 10_0
	var gotLevel uint32
	r, _, _ := syscall.SyscallN(procD3D11CreateDevice,
		0, // adapter
		uintptr(d3dDriverTypeHardware),
		0, // software
		0, // flags
		uintptr(unsafe.Pointer(&levels[0])),
		uintptr(uint32(len(levels))),
		uintptr(7), /* D3D11_SDK_VERSION */ // D3D11_SDK_VERSION
		uintptr(unsafe.Pointer(&dev)),
		uintptr(unsafe.Pointer(&gotLevel)),
		uintptr(unsafe.Pointer(&ctx)),
	)
	if uint32(r) != 0 {
		// Fall back to the WARP software rasterizer.
		LogMessage("[D3D11] Driver: WARP (hardware device creation failed, hr=0x%08x)", uint32(r))
		r, _, _ = syscall.SyscallN(procD3D11CreateDevice,
			0, uintptr(d3dDriverTypeWARP), 0, 0,
			uintptr(unsafe.Pointer(&levels[0])),
			uintptr(uint32(len(levels))),
			uintptr(7), /* D3D11_SDK_VERSION */
			uintptr(unsafe.Pointer(&dev)),
			uintptr(unsafe.Pointer(&gotLevel)),
			uintptr(unsafe.Pointer(&ctx)),
		)
		if uint32(r) != 0 {
			return nil, nil, 0, fmt.Errorf("d3d11: D3D11CreateDevice failed (hr=0x%08x)", uint32(r))
		}
		return dev, ctx, gotLevel, nil
	}
	LogMessage("[D3D11] Driver: HARDWARE (feature level 0x%x)", gotLevel)
	return dev, ctx, gotLevel, nil
}

func dxgiCreateFactory() (*dxgiFactory, error) {
	var f *dxgiFactory
	r, _, _ := syscall.SyscallN(procCreateDXGIFactory1,
		uintptr(unsafe.Pointer(&iidIDXGIFactory[0])),
		uintptr(unsafe.Pointer(&f)),
	)
	if uint32(r) != 0 {
		return nil, fmt.Errorf("dxgi: CreateDXGIFactory1 failed (hr=0x%08x)", uint32(r))
	}
	return f, nil
}

func d3dCompileHLSL(src []byte, entry, target string) ([]byte, error) {
	entryP, err1 := windows.BytePtrFromString(entry)
	targetP, err2 := windows.BytePtrFromString(target)
	if err1 != nil || err2 != nil {
		return nil, fmt.Errorf("d3d11: bad shader entry/target")
	}
	var code, msgs *d3dBlob
	r, _, _ := syscall.SyscallN(procD3DCompile,
		uintptr(unsafe.Pointer(&src[0])),
		uintptr(uint32(len(src))),
		0, 0, 0, // name, defines, include
		uintptr(unsafe.Pointer(entryP)),
		uintptr(unsafe.Pointer(targetP)),
		uintptr(0x800), // D3DCOMPILE_ENABLE_STRICTNESS
		0,              // effects flags
		uintptr(unsafe.Pointer(&code)),
		uintptr(unsafe.Pointer(&msgs)),
	)
	if uint32(r) != 0 {
		msg := ""
		if msgs != nil {
			b := msgs.bytes()
			if i := indexByte(b, 0); i >= 0 {
				b = b[:i]
			}
			msg = string(b)
			msgs.release()
		}
		return nil, fmt.Errorf("d3d11: D3DCompile %s/%s failed (hr=0x%08x): %s", entry, target, uint32(r), msg)
	}
	if msgs != nil {
		msgs.release()
	}
	out := code.bytes()
	code.release()
	return out, nil
}

func hrOK(r uintptr) bool { return uint32(r) == 0 }

func indexByte(b []byte, c byte) int {
	for i, x := range b {
		if x == c {
			return i
		}
	}
	return -1
}
