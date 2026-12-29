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
- M4 : **en cours** — boucle de combat réduite dans `Sim::tick` : physique
  (gravité aérienne, sol y = 0, physique N = immobile), collisions Clsn1 vs
  Clsn2 prises dans la frame AIR courante (`frame_at` avec bouclage),
  `HitDef` simplifié (dégâts, un seul hit par activation), réaction de hit
  état 5000 avec knockback. Testé : `combat_loop_applies_hitdef_damage_and_hitstun`.
  Reste : stage/caméra, GetHitVar complet, garde, hitpause, rounds, corner push.
- M5–M8 : non commencés.
