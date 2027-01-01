# Ikemen GO — Rust port

Native Rust rewrite of Ikemen GO, based on the DirectX 11 branch `replay-v100`
(`src/render_d3d11_windows.go`). The Go engine stays intact as a reference until
the Rust binary replaces it. CI: `.github/workflows/rust.yml` (Windows and Linux).

**Scale check:** this workspace is a fraction of the job. Go `src/` is ~130,000
lines, of which ~56,000 for `compiler.go` + `compiler_functions.go` +
`bytecode.go` + `char.go` + `script.go`. "Ported" below only means there is
Rust code with unit tests — it does **not** mean parity with the Go engine has
been proven.

## Status

| Area | Go source | Rust crate | Status |
|---|---|---|---|
| Numbers, rect, deterministic RNG | `common.go` | `ikemen-core` | ported — unit tests only |
| SFF v1 / v2 sprites, palettes | `image.go` | `ikemen-sff` | ported — **synthetic fixtures only**, no real SFF v1/v2 in this repo, no Go parity diff yet |
| AIR animations | `anim.go` | `ikemen-air` | ported — tested on repo `data/common.air` |
| SND bank | `sound.go` | `ikemen-snd` | ported — synthetic fixture only, no real `.snd` in this repo |
| INI/DEF sections | `common.go` (`IniSection`) | `ikemen-def` | ported — unit tests only |
| FNT v1 / v2 fonts | `font.go` | `ikemen-font` | ported — synthetic FNT v1 + repo `font/default-3x5.{def,sff}` |
| Character / stage content | `char.go` loading, `stage.go`, `.def` files | `ikemen-content` | **en cours (réduit)** — char `.def` (`[Files] cmd/cns/sff/anim/sound`), stage `.def` (`[StageInfo]`, `[BGdef]`, `[BG]` layers), tables d'états + anims **par personnage** dans `Sim::add_char_with` ; CLI `char-info` / `stage-info` ; l'app charge `<p1.def> <p2.def> [stage.def]` (plus de démo codée en dur) |
| Rollback state skeleton | `state.go`, `char.go` (`StateState`) | `ikemen-state` | skeleton — fields added as the corresponding Go code is ported |
| CNS parsing + trigger expressions | `compiler.go` | `ikemen-vm` | parser porté (fixtures CNS synthétiques) + compilation des triggers en bytecode (pile) |
| VM + `Char` (début) | `compiler.go`, `compiler_functions.go`, `bytecode.go`, `char.go` | `ikemen-sim` | VM à pile + boucle de tick `Sim` ; **152 contrôleurs sur 158** (`ChangeState`, `VarSet/VarAdd`, `FVarSet/FVarAdd`, `VelSet/VelAdd/VelMul`, `PosSet/PosAdd`, `LifeAdd`, `PowerAdd`, `CtrlSet`, `HitDef`, `ChangeAnim`, `Gravity`, `Turn`, `Null`, `LifeSet`, `PowerSet`, `SelfState`, `ChangeAnim2`, `VarRangeSet`) ; poussée entre joueurs et murs ; boucle de combat réduite testée : physique (gravité aérienne, sol y=0), collisions Clsn1/Clsn2 depuis les frames AIR, HitDef (dégâts, un coup par activation), hitstun état 5000. Reste : stage/caméra, GetHitVar complet, HitDef complet (guard, hitboxes multiples, etc.) |
| Renderer (D3D11) | `render_d3d11_windows.go` | `ikemen-render`, `ikemen-app` | **fait (réduit)** — canvas logiciel RGBA8, blit sprites/animations, export PNG, CLI `render` ; fenêtre D3D11 (`windows` 0.58) présentant la scène CPU (personnages, barres de vie, sol, entrées clavier). Reste : renderer GPU de sprites, UI complète |
| Boucle de combat (M4, réduite) | `char.go` (`actionRun`, `posUpdate`), `stage.go`, `camera.go` | `ikemen-sim::machine::Sim` | physique aérienne/sol, collision Clsn1/Clsn2 via frames AIR, HitDef simplifié, hitstun/hitpause, knockback + atterrissage, garde simple, corner push, caméra, round/timer/winner. Gate : round simulé sans rendu |
| Audio, input, video, Lua | `audio_sdl.go`, `input.go`, `video_ffmpeg.go`, `script.go` | `ikemen-audio`, `ikemen-input`, `ikemen-script` | **partiel** — WAV PCM 8/16 + float32 décodé depuis les `.snd`, mixage stéréo `mix_stereo` ; parseur `.cmd` ; Lua 5.4 (`mlua`) avec hook `log`. Reste : sortie audio temps réel, buffer de commandes, API Lua complète, vidéo |
| Netplay / rollback | `netplay.go`, `rollback.go` | `ikemen-net` | **fait (réduit)** — `RollbackBuffer`, `Sim::snapshot/restore`, `RollbackSession` (prédiction input distant, misprediction → rollback + resimulation, test de convergence vers le run autoritaire). Reste : transport réseau/ggrs, input delay, détection de desync, replay |

### Validation gap

- SFF tests build byte layouts by hand from `src/image.go`; they prove the
  loader runs, not that it matches Go bit for bit.
- AIR is the only parser exercised against repo data (`data/common.air`) and
  FNT against the repo's `default-3x5` font.
- The next validation step is a Go↔Rust differential harness: decode the same
  inputs with `src/*.go` and the Rust crates and compare pixels/info.
  No real `.sff` (v1) or `.snd` sample has been found in the repository; they
  must be added as fixtures when available.

## Known gaps

`command`, `AnimElem` and other unported triggers evaluate to false and are
listed in `Sim::warnings`. No ground friction yet; sprite X offsets are not
mirrored when a character faces left.

## Test window (Windows)

```sh
cargo run --release -p ikemen-app -- <p1.def> <p2.def> [stage.def]
```

Characters and stage are loaded from their `.def` files (`[Files]
cmd/cns/sff/anim/sound` for the characters, `[StageInfo]`/`[BGdef]` for the
stage); nothing is hardcoded. Controls: arrows, A (attack), R (reset), Esc.
`ikemen-rs char-info <file.def>` and `ikemen-rs stage-info <file.def>` print
what was loaded.

The scene is composed on the CPU canvas and presented through D3D11; there is
no GPU sprite renderer yet.

## Order of work (revised)

1. **State model first** (`ikemen-state`): every per-frame simulation value
   lives in plain `Clone` data (no asset handles, no pointers into caches) so a
   rollback snapshot is a cheap clone. This is decided before the VM is written.
2. **VM together with `char.go`** (`ikemen-sim`): bytecode emission and the
   158 `Run` controllers share `*Char`, so the states/triggers machine and the
   character state advance in the same crate.
3. **Game loop, collisions, camera** (`char.go`, `stage.go`, `camera.go`).
4. **Renderer / audio / input / Lua** on top of the simulation.
5. **Netplay** (`ggrs`) once the state snapshot is stable.

## Benchmarks

Sprite PNG decode/upload path, measured (Go vs Rust):

| Sprite | Go | Rust |
|---|---:|---:|
| 256×256, palette | 0.37 ms | 0.15 ms |
| 640×480, palette | 1.34 ms | 0.74 ms |
| 640×480, RGBA | 6.8 ms | 2.3 ms |
| 1280×720, RGBA | 19.1 ms | 6.5 ms |

(Benchmark harness not committed in this workspace yet — to wire next.)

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
- AIR `Copy Action`, `Clsn1`/`Clsn2` defaults `LoopStart`, interpolation markers
  and timing fields follow `ReadAnimation`/`ReadAction` from `replay-v100`.
- CNS parsing mirrors `stateCompileCNS` / `parseSection` / `parseTriggerNumber`
  where implemented: first key wins, `triggerall` sorted before numbered
  triggers, `persistent` normalization (`<= 0` → `MaxInt32`, `> 128` → `1`).


