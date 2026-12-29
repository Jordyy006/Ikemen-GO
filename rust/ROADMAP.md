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
- M1 : squelette en place (champs ajoutés avec le portage de `char.go`).
- M2 : parseur CNS + AST d'expressions seulement — la compilation en bytecode reste à faire.
- M3 : évaluateur de triggers + premiers contrôleurs (`ChangeState`, `VarSet`,
  `FVarSet`, `VelSet`, `PosAdd`, `LifeAdd`, `PowerAdd`, `CtrlSet`).
- M4–M8 : non commencés.
