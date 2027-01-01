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
| SFF v1 / v2 sprites, palettes | `image.go` | `ikemen-sff` | porté — fixtures synthétiques + **vrai `kfm.sff` v2** (LZ5/PCX/RLE8/RLE5) décodé via test `KFM_DEF` ; correctif LZ5 trouvé par comparaison avec `Lz5Decode` Go. Un diff pixel Go↔Rust complet reste à faire |
| AIR animations | `anim.go` | `ikemen-air` | ported — tested on repo `data/common.air` |
| SND bank | `sound.go` | `ikemen-snd` | ported — synthetic fixture only, no real `.snd` in this repo |
| INI/DEF sections | `common.go` (`IniSection`) | `ikemen-def` | ported — unit tests only |
| FNT v1 / v2 fonts | `font.go` | `ikemen-font` | ported — synthetic FNT v1 + repo `font/default-3x5.{def,sff}` |
| Character / stage content | `char.go` loading, `stage.go`, `.def` files | `ikemen-content` | **en cours (réduit)** — char `.def` (`[Files] cmd/cns/sff/anim/sound`), stage `.def` (`[StageInfo]`, `[BGdef]`, `[BG]` layers), tables d'états + anims **par personnage** dans `Sim::add_char_with` ; CLI `char-info` / `stage-info` ; l'app charge `<p1.def> <p2.def> [stage.def]` (plus de démo codée en dur) |
| Rollback state skeleton | `state.go`, `char.go` (`StateState`) | `ikemen-state` | skeleton — fields added as the corresponding Go code is ported |
| CNS + ZSS parsing / compilation | `compiler.go` (`stateCompileZSS`) | `ikemen-vm`, `ikemen-content` | parseur CNS + front-end ZSS (`[StateDef N; key: value;]`, `if/else`, `let`/`$local`, `call` inliné, `:=`, `ignoreHitPause`) abaissé vers `CnsFile` ; `Common.States` (`data/*.zss`), `data/common.const` et fallback `common1.cns` → `common1.cns.zss` ; **0 avertissement** sur `functions.zss`, `common1.cns.zss`, `demo.zss`, diagnostics explicites avec fichier + ligne pour les constructions non portées (`for`, `switch`, redirections `player(...),`) |
| VM + `Char` (début) | `compiler.go`, `compiler_functions.go`, `bytecode.go`, `char.go` | `ikemen-sim` | VM à pile + boucle de tick `Sim` ; **154 noms reconnus** (dont ~93 cas explicites dans `apply`, les autres enregistrent des valeurs sans effet moteur complet) : distinguer *reconnu*, *compilé* et *implémenté* — voir `SUPPORTED_CONTROLLERS`. Paramètres CSV (`VarRandom range`, `HitDef damage`), `const(...)`, `const240p/480p/720p/1080p`, `Statedef -1`, entités (Explod/Helper/Projectile). Reste : effets réels de `NotHitBy`, `Pause`, `SuperPause`, `PlaySnd`, `DestroySelf`, `BindTo*`, palettes, sauvegarde d'état, stages complets |
| Renderer (D3D11) | `render_d3d11_windows.go` | `ikemen-render`, `ikemen-app` | **fait (réduit)** — canvas logiciel RGBA8, blit sprites/animations, export PNG, CLI `render` ; fenêtre D3D11 (`windows` 0.58) présentant la scène CPU (personnages, barres de vie, sol, entrées clavier). Reste : renderer GPU de sprites, UI complète |
| Boucle de combat (M4, réduite) | `char.go` (`actionRun`, `posUpdate`), `stage.go`, `camera.go` | `ikemen-sim::machine::Sim` | physique aérienne/sol, collision Clsn1/Clsn2 via frames AIR, HitDef simplifié, hitstun/hitpause, knockback + atterrissage, garde simple, corner push, caméra, round/timer/winner. Gate : round simulé sans rendu |
| Audio, input, video, Lua | `audio_sdl.go`, `input.go`, `video_ffmpeg.go`, `script.go` | `ikemen-audio`, `ikemen-input`, `ikemen-script` | **partiel** — WAV PCM 8/16 + float32 décodé depuis les `.snd`, mixage stéréo `mix_stereo` ; parseur `.cmd` ; Lua 5.4 (`mlua`) avec hook `log`. Reste : sortie audio temps réel, buffer de commandes, API Lua complète, vidéo |
| Netplay / rollback | `netplay.go`, `rollback.go` | `ikemen-net` | **fait (réduit)** — `RollbackBuffer`, `Sim::snapshot/restore`, `RollbackSession` (prédiction input distant, misprediction → rollback + resimulation, test de convergence vers le run autoritaire). Reste : transport réseau/ggrs, input delay, détection de desync, replay |

### Validation gap

- SFF unit tests still build synthetic byte layouts; a real Kung Fu Man
  (`kfm.sff`, SFF v2) is validated locally by `KFM_DEF=<kfm.def> cargo test -p
  ikemen-app --test kfm -- --nocapture` (not in this repo: game content is
  gitignored). That test already caught a LZ5 bit-precedence mismatch with
  `src/image.go`.
- AIR is exercised against repo data (`data/common.air`) and FNT against
  `font/default-3x5.{def,sff}`; ZSS is exercised against `data/common1.cns.zss`,
  `data/functions.zss` and `data/demo.zss`.
- Next: a full Go↔Rust differential harness on real KFM / kfm720 / stage / SND
  (dimensions, offsets, palettes, decoded pixels, states, tick-by-tick state).

## Known gaps

- Unsupported ZSS constructs (`for`, `switch`, `player(...),` redirections) and
  unsupported controller parameters are reported in `ZssCompiler::warnings` /
  `StateTable::warnings` / `Sim::warnings` instead of failing silently.
- Many declared controllers are still placeholders (no `NotHitBy`/`HitBy`,
  `Pause`/`SuperPause`, `PlaySnd` effect, `DestroySelf`, `BindTo*`).
- Menus, `config.ini`, `system.def`/`select.def`/`fight.def` are not implemented;
  sprite X offsets are not mirrored when facing left.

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


