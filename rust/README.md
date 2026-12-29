# Ikemen GO — Rust port

This workspace is the incremental Rust rewrite of Ikemen GO, based on the
DirectX 11 branch `replay-v100` (`src/render_d3d11_windows.go`). The Go engine
stays intact as a reference until the Rust binary replaces it.

Builds and tests run in GitHub Actions (`.github/workflows/rust.yml`).

## Porting order

| Phase | Go source | Rust crate | Status |
|---|---|---|---|
| 0. Shared primitives | `src/common.go` (`Atoi`, `Atof`, `IsNumeric`, `IsInt`, `NormalizeRect`) | `ikemen-core` | done |
| 1. Sprites / palettes | `src/image.go` (`SffHeader`, `Sprite`, `readSff`, `loadPalettes`, RLE/LZ5/PNG) | `ikemen-sff` | done (SFF v1 + v2) |
| 1. Animations | `src/anim.go` (`ReadAnimFrame`, `ReadAnimation`, `ReadAction`, `AnimationTable`) | `ikemen-air` | done |
| 1. Sounds | `src/sound.go` (`LoadSndFiltered`, `readSound`) | `ikemen-snd` | container reader done |
| 1. Inspection tool | — | `ikemen-cli` (`ikemen-rs`) | done |
| 1. Fonts / INI | `src/font.go`, `src/iniutils.go`, `IniSection` | `ikemen-font`, `ikemen-def` | done (FNT v1/v2, INI/DEF) |
| 1. Deterministic RNG | `src/common.go` (`Random`, `Rand`, `RandI`, ...) | `ikemen-core::rand` | done |
| 2. CNS/ZSS compiler + VM | `src/compiler.go`, `src/compiler_functions.go`, `src/bytecode.go` | `ikemen-vm` | parser + trigger AST done, bytecode/VM next |
| 3. Combat loop, collisions, camera | `src/char.go`, `src/stage.go`, `src/camera.go`, `src/rect.go` | `ikemen-game` | planned |
| 4. GPU renderer, UI | `src/render*.go`, `src/fightscreen.go`, `src/motif.go` | `ikemen-render` (`wgpu` + `winit`) | planned |
| 4. Audio / video / scripting | `src/audio_sdl.go`, `src/video_ffmpeg.go`, `src/script.go` | `rodio`/`kira`, `ffmpeg-next`, `mlua` | planned |
| 5. State & rollback netcode | `src/state.go`, `src/state_clone.go`, `src/rollback.go` | flat `#[derive(Clone)]` state + `ggrs` | planned |

## CLI

```sh
cargo run -p ikemen-cli -- sff-info <file.sff>
cargo run -p ikemen-cli -- sff-export <file.sff> <group> <number> <out.png>
cargo run -p ikemen-cli -- air-info <file.air>
cargo run -p ikemen-cli -- snd-info <file.snd>
cargo run -p ikemen-cli -- def-info <file.def>
cargo run -p ikemen-cli -- font-info <file.def>
cargo run -p ikemen-cli -- cns-info <file.cns>
```

## Fidelity notes

- Number parsing reproduces `Atoi`/`Atof` quirks from `src/common.go`, including
  lenient trailing characters and the signed-string exponent sign lookup.
- Palette colors are stored as `0xAARRGGBB` (`u32`), matching Go's `Pal32ToBytes`
  little-endian byte order (R, G, B, A).
- `SetRaw` zeroes RGB on fully transparent pixels and does **not** premultiply,
  matching `replay-v100`'s `src/image.go`.
- AIR `Copy Action`, `Clsn1`/`Clsn2` defaults, `LoopStart`, interpolation markers
  and timing fields follow `ReadAnimation`/`ReadAction` from `replay-v100`.
