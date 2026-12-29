# Port rules (rust-anything)

- Port in native Rust only: never bridge Go through cgo and never call the Go binary at runtime.
- Source of truth is the DirectX11 branch replay-v100 of Jordyy006/Ikemen-GO (src/render_d3d11_windows.go).
- Number parsing must reproduce Atoi/Atof quirks from src/common.go, including lenient trailing characters and the signed-string exponent sign lookup.
- Palette colors use the engine's packed 0xAARRGGBB layout (R,G,B,A bytes); SetRaw zeroes RGB on fully transparent pixels and does not premultiply.
- AIR Copy Action, Clsn1/Clsn2 defaults, LoopStart, interpolation markers and timing fields follow ReadAnimation/ReadAction from replay-v100.
