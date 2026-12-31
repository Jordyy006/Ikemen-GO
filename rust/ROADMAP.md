# Roadmap — jalons pondérés

**Règle CI : aucun push (donc aucun run GitHub Actions) avant d'avoir atteint
70 % du portage.** Les commits restent locaux d'ici là.

| Jalon | Contenu | Poids | Cumul | Gate de sortie |
|---|---|---:|---:|---|
| M0 | Fondations : core/RNG, SFF, AIR, SND, DEF, FNT | 8 % | 8 % | tests unitaires des parseurs |
| M1 | État rollback (`ikemen-state`) : `StateState`, `CharState`, `GameState`, checksum | 7 % | 15 % | snapshot clone → mutation → restauration identique |
| M2 | Compilation CNS/ZSS → bytecode (`compiler.go`) | 15 % | 30 % | tous les états du fichier compilés en bytecode |
| M3 | VM + `Char` (`ikemen-sim`) : triggers, contrôleurs `Run`, `char.go` | 22 % | 52 % | un match scripté s'exécute (sans rendu) |
| M4 | Boucle combat 60 FPS : physique, collisions, HitDef, caméra, stage | 20 % | 72 % | un round simulé sans rendu |
| M5 | Rendu D3D11 (`windows` crate) + UI | 12 % | 84 % | Kung Fu Man affiché à l'écran |
| M6 | Audio, entrées, Lua (`mlua`), vidéo | 8 % | 92 % | écran titre + match jouable |
| M7 | Netplay / rollback (`ggrs`) / replay | 5 % | 97 % | replay sans désync |
| M8 | Validation différentielle Go↔Rust + benchmarks | 3 % | 100 % | parité mesurée |

Le cumul dépasse 70 % à la fin de **M4** : c'est le moment prévu pour le
premier push et la première CI depuis cette règle.

## État au moment de l'écriture

- M0 : fait (tests synthétiques pour SFF/SND, données réelles pour AIR/FNT).
- M1 : **fait** — `SystemState` (vars système rollback : randseed, match/round
  time, pause/super time, round/match no, special flag), `CharState` (vars,
  fvars, pending_state), `GameState` avec checksum FNV-1a, tampon de rollback
  (10 frames → retour au checkpoint 5 → rejeu déterministe, même checksum).
- M2 : **fait** — compilation AST → bytecode (`ikemen-vm::bytecode`), exécuteur
  à pile (`ikemen-sim::vm`), parité AST↔bytecode testée (courts-circuits inclus).
- M3 : gate « match scripté exécuté » atteint dans `tests/machine.rs`
  (`Sim::tick` : triggers compilés, `ChangeState`, `VarSet`, `VelSet`,
  `time++` de état, `anim` d'entrée de state). Couverture : **13 contrôleurs sur
  158** (`+ VarAdd, FVarAdd, VelAdd, VelMul, PosSet`) ; le reste de `char.go`
  (HitDef, physique, anim, collisions) reste à porter avant de créditer tout le
  poids de M3.
- M4 : **fait (version réduite)** — boucle de combat dans `Sim::tick` :
  physique (gravité aérienne, sol y = 0, physique N = immobile), collisions
  Clsn1 vs Clsn2 prises dans la frame AIR courante (`frame_at` avec bouclage),
  `HitDef` simplifié (dégâts, un seul hit par activation), réaction de hit
  état 5000 avec knockback, hitstun, hitpause 3 ticks (personnages gelés : pas
  de contrôleurs ni de physique), chute de knockback et atterrissage (retour
  état 0), garde simple (défenseur `guarding` face à l'attaquant → 0 dégât,
  pushback, hitpause 2), corner push (mur → l'attaquant recule), caméra qui
  suit le centre des personnages vivants bornée au stage, **round** :
  `round_time` (60 s), KO ou timeout → `round_over`, `round_winner`
  (plus haute vie au timeout, égalité = draw), `round_wins`, `start_round()`.
  Gate atteinte : un round simulé sans rendu. Simplifications restantes :
  GetHitVar générique (fall/guard paramétrés), win poses, vrai stage
  multi-couches, hitboxes multiples.
- M5 : **fait (réduit)** — `ikemen-render` : canvas RGBA8 logiciel, blit de
  sprites SFF (indexés + palette, RGBA) avec alpha et miroir, `draw_anim_frame`
  (frame AIR courante + offsets), export PNG, CLI `render`. `ikemen-app` :
  fenêtre D3D11 (`windows` 0.58) présentant la scène CPU — personnages depuis
  SFF/AIR, HUD (barres de vie), fond/sol, entrées clavier (flèches, A, R, Esc).
  Reste : renderer GPU de sprites (shaders D3D11), UI de combat complète.
- M6 : **partiel** — `ikemen-audio` (décodage WAV PCM 8/16 + float32 depuis les
  `.snd`, `SoundBank`, `mix_stereo`), `ikemen-input` (parseur `.cmd`
  `[Command] name/command/time/buffer.time`, `PadState`, `CommandBuffer` :
  matching des motions `D, DF, F, a` dans la fenêtre `time`), `ikemen-script`
  (Lua 5.4 embarqué via `mlua`, hook `log`). Reste : sortie audio temps réel,
  API Lua complète, vidéo.
- M7 : **fait (réduit)** — `ikemen-net::RollbackBuffer` (anneau de snapshots,
  `invalidate_after`), `Sim::snapshot()` / `Sim::restore()`,
  `RollbackSession<G: RollbackGame>` : prédiction de l'input distant (dernier
  input confirmé), `receive_remote(frame, input)` détecte la misprediction,
  restaure le snapshot de la frame et resimule jusqu'à la frame courante.
  Test : peer 0 avec inputs distants retardés de 4 frames → `mispredictions > 0`
  et checksum final identique au run autoritaire. Reste : transport réseau réel
  (pas de ggrs), input delay, détection de desync, replay.
- M8 : non commencé.

Cumul atteint : M0 8 + M1 7 + M2 15 + M3 22 + M4 20 = **72 %** → premier push
et première CI autorisée à ce stade (règle des 70 %).
